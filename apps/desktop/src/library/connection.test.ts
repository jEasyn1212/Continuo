import { expect, test } from "vitest";
import {
  beyond,
  problems,
  redirected,
  toFile,
  toForm,
  type ConnectionFields,
} from "./connection";

const HTTP: ConnectionFields = {
  description: "目录",
  transport: "http",
  url: "https://a.invalid/mcp",
  headers: { Authorization: "Bearer ${secret:pass}", "X-Room": "3" },
  targets: { exclude: ["codex"] },
};
const form = (more: ConnectionFields = {}) => toForm({ ...HTTP, ...more });

test("A connection goes through the form unchanged, with the settings of one agent as written", () => {
  const own =
    "[x.codex] # mine\nstartup_timeout_sec = 30.0\n\n[x.codex.more]\na = 1\n";
  const file = toFile(form(), beyond(`transport = "http"\n\n${own}`)!.own);
  expect(file).toBe(
    [
      'description = "目录"',
      'transport = "http"',
      'url = "https://a.invalid/mcp"',
      "",
      "[headers]",
      'Authorization = "Bearer ${secret:pass}"',
      'X-Room = "3"',
      "",
      "[targets]",
      'exclude = ["codex"]',
      "",
      own,
    ].join("\n"),
  );
  expect(
    toFile(
      toForm({
        transport: "stdio",
        command: "npx",
        args: ["-y", 'say "hi"'],
        cwd: "~/x",
        env: { "a.b": "1", TOKEN: "${secret:t}" },
      }),
    ),
  ).toBe(
    'transport = "stdio"\ncommand = "npx"\nargs = ["-y", "say \\"hi\\""]\ncwd = "~/x"\n' +
      '\n[env]\n"a.b" = "1"\nTOKEN = "${secret:t}"\n',
  );
});

test("A file the form would lose something of is not offered", () => {
  expect(beyond('x.codex.a = 1\ntransport = "http"\n')).toBeNull();
  expect(beyond('description = """\nlong\n"""\n')).toBeNull();
  expect(beyond('# why\ntransport = "http"\n')).toEqual({
    own: "",
    comments: true,
  });
});

test.each([
  [form(), []],
  [form({ url: "ftp://a.invalid" }), ["地址要以 https:// 或 http:// 开头。"]],
  [form({ url: "https://me:pw@a.invalid" }), [/账号和密码/]],
  [form({ url: "https://a.invalid/?api_key=abc" }), [/「api_key」像是密钥/]],
  [form({ url: "https://a.invalid/?api_key=${secret:pass}" }), []],
  [form({ headers: { Authorization: "Bearer abc" } }), [/要用密钥/]],
  [form({ headers: { Room: "1", room: "2" } }), [/写了两次/]],
  [toForm({ transport: "stdio" }), ["填上启动命令。"]],
])("What is wrong is said before anything is asked (%#)", (value, found) => {
  expect(problems(value)).toEqual(
    found.map((f) => (f instanceof RegExp ? expect.stringMatching(f) : f)),
  );
});

test("Only a secret that stays while the destination changes is warned about", () => {
  const url = "https://b.invalid/mcp";
  expect(redirected(form(), form({ url }))).toEqual(["pass"]);
  expect(redirected(form(), form({ url, headers: {} }))).toEqual([]);
  expect(
    redirected(form(), form({ headers: { Token: "${secret:pass}" } })),
  ).toEqual([]);
  const env = { TOKEN: "${secret:pass}" };
  const run = (args: string[]) =>
    toForm({ transport: "stdio", command: "npx", args, env });
  expect(redirected(run(["a"]), run(["b"]))).toEqual(["pass"]);
});
