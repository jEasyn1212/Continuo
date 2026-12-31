/**
 * 测试夹具：Codex 有一条带密钥的连接，收进了库；一份 `config.toml` 三份配置都读得到。
 * 连接要用的程序都是假的，从来不运行。
 */
import { chmodSync, mkdirSync, symlinkSync } from "node:fs";
import path from "node:path";
import { expect } from "vitest";
import type { Lab } from "./lab.testing";

type Json = Record<string, any>;
export const CONFIG = ".codex/config.toml";
export const VALUE = "paper-crane-0123456789-value";
/** 配置文件里有几处写着这个密钥。 */
export const holdsValue = (lab: Lab) =>
  lab.read(CONFIG).split(VALUE).length - 1;

/** 这台电脑上的 `fold-mcp` 是哪个程序，Codex 的几份配置都一样。 */
export function program(lab: Lab, name: string) {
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
/** 连接和密钥已经在库里，Codex 自己的文件里也还有原来的。 */
export async function stored(lab: Lab) {
  lab.codex();
  for (const profile of ["work", "personal"])
    lab.put(`.codex/${profile}.config.toml`, 'model = "x"\n');
  lab.put(
    CONFIG,
    `[mcp_servers.fold]\ncommand = "fold-mcp"\n\n[mcp_servers.fold.env]\nPAPER_TOKEN = "${VALUE}"\n`,
  );
  lab.privateLibrary();
  program(lab, "fold");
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
/** 只有「工作」那份有这条连接，另外两份只是读得到那个文件。 */
export async function desk(lab: Lab) {
  await stored(lab);
  lab.reviewed({
    "sets/personal.toml": 'title = "个人"\n',
    "layouts/default.toml":
      'title = "纸馆"\n\n[[targets]]\nid = "codex"\nagent = "codex"\nhome = "~/.codex"\nnative_profiles = { work = "work", personal = "personal" }\n',
  });
  // 换成一台还没有这条连接的电脑。
  lab.put(CONFIG, 'model = "paper"\n');
  lab.cli("sync");
}
/** 再来一条用同一把密钥的连接，都写好了，还没允许。 */
export async function two(lab: Lab) {
  await desk(lab);
  lab.reviewed({
    "mcp/crane.toml": lab.read("library/mcp/fold.toml"),
    "sets/work.toml": lab
      .read("library/sets/work.toml")
      .replace(/^mcp = \[[^\]]*\]/m, 'mcp = ["crane", "fold"]'),
  });
  lab.cli("sync");
  lab.confirm("apply", "--target", "codex/work");
  expect(lab.read(CONFIG)).toContain("mcp_servers.crane");
  expect(holdsValue(lab)).toBe(0);
}
/** 几条用不同办法启动程序的连接。 */
export async function programs(lab: Lab, ...all: string[]) {
  await desk(lab);
  const tool = (at: string, link?: string) => {
    lab.put(link ?? at, "#!/bin/sh\nexit 1\n");
    chmodSync(path.join(lab.home, link ?? at), 0o755);
    if (link) {
      mkdirSync(path.dirname(path.join(lab.home, at)), { recursive: true });
      symlinkSync(path.join(lab.home, link), path.join(lab.home, at));
    }
    return path.join(lab.home, at);
  };
  const at = {
    // 包管理器装的那种：一个链接，指着现在的版本。
    linked: tool(".local/bin/paper-scan", "cellar/1/paper-scan"),
    other: tool(".bun/bin/paper-scan"),
    lamp: tool(".cargo/bin/paper-lamp"),
    hidden: tool("tools/paper-press"),
  };
  const fold = lab.read("library/mcp/fold.toml");
  const starts = (command: string, ...args: string[]) =>
    fold.replace(
      /^command = .*$/m,
      `command = ${JSON.stringify(command)}\nargs = ${JSON.stringify(args)}`,
    );
  lab.reviewed({
    "mcp/scan.toml": starts("paper-scan", "-y", "@paper/scan"),
    "mcp/lamp.toml": starts("paper-lamp", "https://lamp.invalid/mcp"),
    "mcp/press.toml": starts("paper-press"),
    "mcp/mint.toml": starts("paper-press", "--mint"),
    "mcp/torn.toml": starts("paper-lamp", "./torn.js"),
    "sets/work.toml": lab
      .read("library/sets/work.toml")
      .replace(/^mcp = \[[^\]]*\]/m, `mcp = ${JSON.stringify(all)}`),
  });
  lab.cli("sync");
  lab.confirm("apply", "--target", "codex/work");
  expect(holdsValue(lab)).toBe(0);
  return at;
}
