// 第一次打开这几页接真实服务：第一台收进来、换过去、再收一批，第二台只凭仓库地址和恢复口令取回来。
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { readFileSync } from "node:fs";
import { afterEach, expect, test, vi } from "vitest";
import { Lab, ownerDouble } from "../../common/lab.testing";
import { LONG, page, says } from "../../common/real.testing";
import { App } from "../../shell/App";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));

/** 都是假的，页面上和给页面的回答里都不许出现。 */
const TOKEN = "fictional-heron-pencil-4";
const SECOND = "fictional-stork-eraser-5";
const skill = (name: string) =>
  `---\nname: ${name}\ndescription: ${name}\n---\nFold once.\n`;
const OWN = "Said on this machine only.\n";

const labs: Lab[] = [];
afterEach(async () => {
  cleanup();
  for (const lab of labs.splice(0)) await lab.close();
});

const type = async (label: string, value: string) => {
  const field = await screen.findByLabelText(label, {}, LONG);
  act(() => {
    fireEvent.change(field, { target: { value } });
    fireEvent.blur(field);
  });
};
const at = (title: string | RegExp) =>
  waitFor(() => {
    const now = screen.getByRole("heading", { level: 1 });
    expect(now.textContent, page()).toMatch(title);
  }, LONG);
/** 每做完一步都会重新读一遍，那时按钮按不动。 */
const press = (name: string | RegExp, hidden = false) =>
  waitFor(() => {
    const [button] = screen.getAllByRole<HTMLButtonElement>("button", {
      name,
      hidden,
    });
    expect(button.disabled, page()).toBe(false);
    act(() => void fireEvent.click(button));
  }, LONG);
/** 一步里可能接着问两次，等上一个问题收走了才算答完。 */
async function yes() {
  await press("去确认");
  await waitFor(
    () =>
      expect(
        screen
          .queryAllByRole<HTMLButtonElement>("button", { name: "去确认" })
          .filter((button) => !button.disabled),
        page(),
      ).toEqual([]),
    LONG,
  );
}
const confirmed = async (name: string | RegExp, hidden = false) => {
  await press(name, hidden);
  await yes();
};
const go = (entry: string) => {
  cleanup();
  history.replaceState(null, "", `#/start${entry}`);
  render(<App />);
};

// 连私有仓库、换过去都要机主确认，没有替身就不跑。
test.runIf(ownerDouble())(
  "第一台收进来换过去、再收一批，第二台取回来写进去，密钥没有允许就不写",
  async () => {
    const [desk, travel] = [new Lab(), new Lab()];
    labs.push(desk, travel);
    const heard: string[] = [];
    const sit = (lab: Lab) => {
      localStorage.clear();
      invoke.mockImplementation(
        async (...call: Parameters<typeof lab.invoke>) => {
          const said = await lab.invoke(...call);
          heard.push(JSON.stringify(said));
          return said;
        },
      );
      go("");
    };
    for (const lab of labs) lab.codex();
    desk.put(".claude/skills/fold/SKILL.md", skill("fold"));
    desk.put(
      ".claude.json",
      JSON.stringify({
        account: "paper",
        mcpServers: Object.fromEntries(
          Object.entries({ press: TOKEN, crane: SECOND }).map(([id, token]) => [
            id,
            {
              type: "http",
              url: `https://${id}.paper.invalid/mcp`,
              headers: { Authorization: `Bearer ${token}` },
            },
          ]),
        ),
      }),
    );
    for (const file of [".claude/CLAUDE.md", ".codex/AGENTS.md"])
      travel.put(file, OWN);
    desk.bare();
    travel.remote = desk.remote;
    travel.paper = desk.paper;
    const before = desk.read(".claude.json");

    sit(desk);
    await press(/^从这台电脑开始/);
    await type("文件夹", "~/library");
    await type("这台电脑叫", "studio-mac");
    await type("私有仓库", desk.remote);
    await press("建好，去连仓库");
    await at("连上私有仓库");
    await says("能往仓库推送的人或设备写的文字，会自动生效");
    // 一下按钮，先认下要看的，再连。
    await confirmed("知道了，连上仓库");
    await yes();
    await at(/^找到 \d+ 份配置/);
    await says("还没设恢复口令。");
    // 不碰跑测试的人的钥匙串。那个按钮收在一句问话后面。
    await confirmed("改存成文件", true);
    await confirmed(/^设口令/);
    await confirmed("收进来");
    await at("让 agent 换用这一份");
    // 只是收进来：agent 的文件一个字没动。
    expect(desk.read(".claude.json")).toBe(before);
    await says("这 2 条连接会先断开");
    await confirmed("换过去");
    await at("换好了");
    await says("2 条连接要用密钥");
    for (const token of [TOKEN, SECOND])
      expect(desk.read(".claude.json")).not.toContain(token);
    expect(JSON.parse(desk.read(".claude.json")).account).toBe("paper");

    await press("关掉");
    await waitFor(() => expect(location.hash).not.toContain("start"), LONG);

    desk.put(".claude/skills/kite/SKILL.md", skill("kite"));
    go("/import_more");
    await at("挑要加进来的");
    await confirmed("收进来");
    await waitFor(
      () =>
        expect(desk.read("library/skills/kite/SKILL.md")).toBe(skill("kite")),
      LONG,
    );
    await at("写进 agent");
    await confirmed(/^(再)?换/);
    await at("换好了");
    desk.cli("sync");

    sit(travel);
    await press(/^从私有仓库恢复/);
    await type("仓库地址", desk.remote);
    await type("文件夹", "~/library");
    await type("这台电脑叫", "travel-mac");
    await confirmed("取回来");
    await at("打开密钥");
    await confirmed("改存成文件", true);
    await confirmed("输入口令");
    await confirmed("知道了，同步");
    await at("写进这台电脑");
    await press(/^用这一套/);
    await yes();
    await confirmed("写进去");
    await at("都写好了");
    await says("2 条连接要用密钥");

    for (const id of ["fold", "kite"])
      expect(travel.read(`.claude/skills/${id}/SKILL.md`)).toBe(skill(id));
    // 这台电脑自己原来写的还在，后面接着库里的。
    for (const file of [".claude/CLAUDE.md", ".codex/AGENTS.md"])
      expect(travel.read(file), file).toBe(OWN + desk.read(file));
    const paper = readFileSync(desk.paper, "utf8");
    for (const secret of [TOKEN, SECOND, paper])
      expect(heard.filter((said) => said.includes(secret))).toEqual([]);
  },
);

test.runIf(ownerDouble())(
  "库里已经有了，又装了一家：只接上它，不收内容",
  async () => {
    const lab = new Lab();
    labs.push(lab);
    localStorage.clear();
    invoke.mockImplementation(lab.invoke);
    lab.put(".claude/skills/fold/SKILL.md", skill("fold"));
    lab.cli("init", "--repo", "~/library", "--device", "paper-desk");
    const sources = [{ agent: "claude-code", root: "~/.claude" }];
    const preview = async (params: object) =>
      (
        (await lab.invoke("api_call", {
          method: "import.batch_preview",
          params: { sources, ...params },
        })) as { data: Record<string, any> }
      ).data;
    const choices = Object.fromEntries(
      (await preview({})).items.map((i: Record<string, string>) => [
        i.key,
        { id: i.id, set: "common", only: ["claude-code"] },
      ]),
    );
    await lab.confirmed("import.batch_commit", {
      ...{ sources, choices, preview: (await preview({ choices })).digest },
    });
    const entries = () =>
      (lab.cli("call", "library.list").entries as Record<string, string>[])
        .filter((e) => ["note", "skill", "mcp"].includes(e.kind))
        .map((e) => `${e.kind}/${e.id}`)
        .sort();
    const held = ["note/claude-code-instructions", "skill/fold"];
    expect(entries()).toEqual(held);

    // 新装的那家读着同样的字，没有别的要收。
    lab.codex();
    lab.put(".codex/AGENTS.md", lab.read(".claude/CLAUDE.md"));
    go("/import_more");
    await at("挑要加进来的");
    await says("新的，会接上");
    await confirmed("只接上，不收内容");
    await at("写进 agent");
    expect(entries()).toEqual(held);
    expect(lab.read("library/layouts/default.toml")).toContain("~/.codex");
  },
);
