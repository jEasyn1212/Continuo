// 一条连接接真实服务：改网址、新建；允许它用密钥、收回、换成别的程序。Codex 的三份配置读同一个
// `config.toml`，里面那条连接要启动一个程序。
import { createHash } from "node:crypto";
import { chmodSync, readFileSync } from "node:fs";
import path from "node:path";
import { cleanup, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../../common/lab.testing";
import {
  answer,
  choose,
  click,
  fill,
  holds,
  LONG,
  open,
  page,
  region,
  says,
} from "../../common/real.testing";
import {
  CONFIG,
  desk,
  holdsValue,
  program,
  programs,
  stored,
  two,
  VALUE,
} from "../../common/secrets.testing";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

const confirming = test.runIf(ownerDouble());
type Json = Record<string, any>;
let lab: Lab;
beforeEach(() => {
  lab = new Lab();
  invoke.mockReset().mockImplementation(lab.invoke);
});
afterEach(() => {
  cleanup();
  return lab.close();
});
const sample = (file: string) =>
  readFileSync(
    path.resolve(
      import.meta.dirname,
      "../../../../../fixtures/format-v1/sample-repo/secrets",
      file,
    ),
  );

confirming(
  "改网址先说密钥会交给新地址，单家设置原样保留；再新建一条给出去",
  async () => {
    lab.shelves();
    const cipher = sample("archive-pass.age");
    const own = "[x.codex]\nstartup_timeout_sec = 30\n";
    const source = (host: string) =>
      `transport = "http"\nurl = "https://${host}/mcp"\n\n[headers]\nAuthorization = "Bearer \${secret:archive-pass}"\n\n${own}`;
    lab.reviewed({
      "secrets/archive-pass.age": cipher,
      "secrets/manifest.toml": `[[files]]\npath = "secrets/archive-pass.age"\ngeneration = 1\nsha256 = "${createHash("sha256").update(cipher).digest("hex")}"\n`,
      "secrets/recipients.toml": sample("recipients.toml"),
      "secrets/recovery-key.age": sample("recovery-key.age"),
      "mcp/press.toml": source("press.paper.invalid"),
    });
    open("connections/press");
    await fill("网址", "https://new.paper.invalid/mcp");
    await holds(
      "网址换了，密钥没换。保存后 archive-pass 会交给 https://new.paper.invalid/mcp，要重新允许。",
    );
    await click(/^保存/);
    await answer("去确认");
    await waitFor(
      () =>
        expect(lab.read("library/mcp/press.toml")).toBe(
          source("new.paper.invalid"),
        ),
      LONG,
    );
    await says("存好了");

    open("connections/+new");
    await fill("英文名", "shop");
    await fill("网址", "https://shop.paper.invalid/${secret:archive-pass}");
    await holds("完整的 http 或 https 地址");
    await fill("网址", "https://shop.paper.invalid/mcp");
    // 新的先给全部配置，不要的自己去掉。
    await holds("建好以后给 1 份配置");
    const given = () => lab.read("library/sets/common.toml").includes("shop");
    expect(given()).toBe(false);
    // 先建好，再给 agent，各确认一次。
    await click(/^建好/);
    await answer("去确认");
    await waitFor(
      () =>
        expect(lab.read("library/mcp/shop.toml")).toContain(
          "shop.paper.invalid",
        ),
      LONG,
    );
    await answer("去确认");
    await waitFor(() => expect(given()).toBe(true), LONG);
    await says("连接建好了");
  },
);

confirming(
  "允许以后说清谁读得到；情况变了就失效，能重新允许，也能收回",
  async () => {
    await desk(lab);
    lab.confirm("apply", "--target", "codex/work");
    expect(lab.read(CONFIG)).not.toContain(VALUE);
    open("connections/fold/allow");
    // 「个人」那份还没写到这台电脑上。
    await holds("Codex · 默认 没有这条连接，也读得到密钥");
    expect(page()).not.toContain("个人");
    await click("允许用密钥");
    expect(lab.read(CONFIG)).not.toContain(VALUE);
    await answer("去确认");
    await holds("已写进 Codex · 工作 的配置文件");
    expect(lab.read(CONFIG)).toContain(VALUE);

    // 多了一个读得到的：密钥先拿出来，退回那次写入也不会把它放回去。
    open("agents/codex%2Fpersonal/left");
    const plan = await region("写入预览");
    expect(plan.textContent).toMatch(/再允许一次/);
    await click("写进去", plan);
    await answer("去确认");
    await says(/^写了 \d+ 个文件/);
    expect(lab.read(CONFIG)).not.toContain(VALUE);
    open("agents/codex%2Fpersonal/history");
    await click("退回到这之前…", (await says(/最近一次/)).closest("li")!);
    const back = await region("退回预览");
    await within(back).findByRole("button", { name: "退回这次写入" }, LONG);
    expect(back.textContent).toContain("再允许一次");

    open("connections/fold/allow");
    await holds("个人");
    expect(page()).toMatch(/Codex · 个人.*没有这条连接，也读得到密钥/);
    await click("允许用密钥");
    await answer("去确认");
    await holds("已写进 Codex · 工作 的配置文件");
    expect(lab.read(CONFIG)).toContain(VALUE);

    // 换了程序，以前的允许就不算数了，文件里还留着。
    program(lab, "other");
    open("connections/fold/allow");
    await holds("other");
    await screen.findByRole("button", { name: "允许用密钥" }, LONG);
    open("connections/fold/revoke");
    await says("需要再允许一次，文件里还有旧值。");
    await click("收回");
    await answer("去确认");
    await holds("已经把写进去的那一处换回密钥名。文件里没有它的密钥了。");
    expect(lab.read(CONFIG)).not.toContain(VALUE);
    open("connections/fold/allow");
    await screen.findByRole("button", { name: "允许用密钥" }, LONG);
    expect(page()).not.toContain("还有旧值");
  },
);

confirming("两条连接用同一把密钥：各允许各的，各收回各的", async () => {
  await two(lab);
  const held = () => holdsValue(lab);
  for (const [name, count] of [
    ["crane", 1],
    ["fold", 2],
  ] as const) {
    open(`connections/${name}/allow`);
    await click("允许用密钥");
    await answer("去确认");
    await holds("已写进 Codex · 工作 的配置文件");
    expect(held()).toBe(count);
  }
  open("connections/crane/revoke");
  await click("收回");
  await answer("去确认");
  // 另一条用的是同一把。
  await holds("已经把写进去的那一处换回密钥名。相同内容还留在文件里，没有动。");
  expect(held()).toBe(1);
  expect(page()).not.toContain("文件里没有它的密钥了");

  // 手改过的：说在第几行，只去掉密钥，手写的留着。
  lab.put(
    CONFIG,
    lab
      .read(CONFIG)
      .replace(/(\[mcp_servers\.fold\]\n)/, '$1args = ["--mine"]\n'),
  );
  open("connections/fold/revoke");
  await screen.findByRole("button", { name: "收回" }, LONG);
  expect(page()).toMatch(/被手工改过，第 \d+ 行还有允许使用的密钥/);
  expect(page()).not.toContain("命令行");
  await click("收回");
  await answer("去确认");
  await holds("备份里还有旧的密钥");
  expect(held()).toBe(0);
  expect(lab.read(CONFIG)).toContain("--mine");
});

confirming("选错了程序，允许以后也能换；一起用它的那条要重新允许", async () => {
  const at = await programs(lab, "mint", "press");
  const uses = (file: string) =>
    lab.read(CONFIG).split(`command = ${JSON.stringify(file)}`).length - 1;
  const FIELD = "填 paper-press 的完整路径";
  open("connections/press/allow");
  await fill(FIELD, at.other);
  await click("允许用密钥");
  await answer("去确认");
  await holds("已写进 Codex · 工作 的配置文件");
  open("connections/mint/allow");
  await click("允许用密钥");
  await answer("去确认");
  await holds("已写进 Codex · 工作 的配置文件");
  expect([uses(at.other), holdsValue(lab)]).toEqual([2, 2]);

  open("connections/press/allow");
  await holds(".bun/bin/paper-scan");
  await click("换成别的程序");
  await holds("mint 也用这个程序，会一起换。已经允许过的要重新允许。");
  await click("不换了");
  await click("换成别的程序");
  await choose("radio", /自己填路径/);
  await fill(FIELD, "/nowhere/paper-press");
  // 当场就不收，不会拿去让人确认。
  await click("允许用密钥");
  await holds("请选择普通的可执行文件，或填写它的绝对路径。");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(uses(at.other)).toBe(2);
  // 填过的还在，接着改。
  const field = () => screen.getByLabelText<HTMLInputElement>(FIELD);
  await waitFor(() => expect(field().disabled).toBe(false), LONG);
  expect(field().value).toBe("/nowhere/paper-press");
  await fill(FIELD, at.hidden);
  await click("允许用密钥");
  await answer("去确认");
  await holds("已写进 Codex · 工作 的配置文件");
  expect([uses(at.hidden), uses(at.other)]).toEqual([1, 1]);

  open("connections/mint/allow");
  await holds("tools/paper-press");
  await click("允许用密钥");
  await answer("去确认");
  await holds("已写进 Codex · 工作 的配置文件");
  expect([uses(at.hidden), uses(at.other), holdsValue(lab)]).toEqual([2, 0, 2]);
});

confirming("只记下、还没写进文件的，收回时不说动过文件", async () => {
  await desk(lab);
  const before = lab.read(CONFIG);
  open("connections/fold/allow");
  await click("允许用密钥");
  await answer("去确认");
  await says(/已记下，没改文件/);
  open("connections/fold/revoke");
  await says("只记下了允许，还没写进文件。");
  await click("收回");
  await answer("去确认");
  await holds("不再记着这次允许，没有改文件。");
  expect(page()).not.toMatch(/没有它的密钥了|还留在文件里/);
  expect(lab.read(CONFIG)).toBe(before);
});

confirming(
  "还原到交接前放回去的，可能是自己原来写的：收回也不动它",
  async () => {
    await stored(lab);
    lab.reviewed({
      "layouts/default.toml":
        'title = "纸馆"\n\n[[targets]]\nid = "claude"\nagent = "claude-code"\nhome = "~/.claude"\n\n[[targets]]\nid = "codex"\nagent = "codex"\nhome = "~/.codex"\nnative_profiles = { work = "work" }\n',
    });
    lab.cli("sync");
    const mine = lab.read(CONFIG);
    const { plan, blockers } = lab.cli("call", "local.takeover_preview");
    expect(blockers).toEqual([]);
    const { batch_id: batch } = (await lab.confirmed("local.takeover", {
      plan,
    })) as Json;
    expect(lab.read(CONFIG)).not.toContain(VALUE);
    open("connections/fold/allow");
    await click("允许用密钥");
    await answer("去确认");
    await holds("已写进 Codex");
    expect(lab.read(CONFIG)).toContain(VALUE);
    await lab.confirmed("local.takeover_revert", { batch });
    expect(lab.read(CONFIG)).toBe(mine);

    open("connections/fold/revoke");
    await holds("可能是你自己原来写的");
    await click("收回");
    await answer("去确认");
    await holds(
      "只取消了允许记录，没有改配置文件。相同内容还留在文件里，没有动，以后不再提醒。",
    );
    expect(lab.read(CONFIG)).toBe(mine);
    open("connections/fold/revoke");
    await waitFor(() => expect(page()).toContain("不再允许用密钥"), LONG);
    expect(page()).not.toContain("可能是你自己原来写的");
  },
);

confirming(
  "读不了的程序不能交给它，换一个就行；参数不对的换程序也没用",
  async () => {
    const at = await programs(lab, "lamp", "torn");
    const uses = (file: string) =>
      lab.read(CONFIG).split(`command = ${JSON.stringify(file)}`).length - 1;
    chmodSync(at.lamp, 0o111);
    open("connections/lamp/allow");
    await holds("无法读取所选程序");
    await fill("填 paper-lamp 的完整路径", at.hidden);
    await click("允许用密钥");
    await answer("去确认");
    await holds("已写进 Codex · 工作 的配置文件");
    expect([uses(at.hidden), holdsValue(lab)]).toEqual([1, 1]);
    open("connections/torn/allow");
    await holds("指向库里不存在的文件");
    expect(screen.queryByRole("button", { name: /^允许/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "换成别的程序" })).toBeNull();
  },
);
