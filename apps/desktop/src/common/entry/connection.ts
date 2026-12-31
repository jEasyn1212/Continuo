import { ServiceError } from "..";
import type { Entry } from "./types";

/** `fields` of an MCP connection, as `library.read` returns them. */
export interface ConnectionFields {
  description?: string;
  transport?: string;
  url?: string;
  headers?: Record<string, string>;
  command?: string;
  args?: string[];
  env?: Record<string, string>;
  cwd?: string;
  targets?: { exclude?: string[] };
  x?: Record<string, unknown>;
}
/** One header or environment variable. A secret is only ever named. */
export interface Pair {
  name: string;
  value: string;
  /** Name of the secret that takes the place of `value`; `null` for plain text. */
  secret: string | null;
  bearer: boolean;
}
export interface Form {
  description: string;
  transport: "http" | "stdio";
  url: string;
  headers: Pair[];
  command: string;
  args: string[];
  env: Pair[];
  cwd: string;
  exclude: string[];
}

const REF = /^(Bearer )?\$\{secret:([^}]+)\}$/;
const pairs = (table: Record<string, string> = {}): Pair[] =>
  Object.entries(table).map(([name, value]) => {
    const [, bearer, secret = null] = REF.exec(value) ?? [];
    return { name, value: secret ? "" : value, secret, bearer: !!bearer };
  });
export const toForm = (fields: ConnectionFields): Form => ({
  description: fields.description ?? "",
  transport: fields.transport === "stdio" ? "stdio" : "http",
  url: fields.url ?? "",
  headers: pairs(fields.headers),
  command: fields.command ?? "",
  args: fields.args ?? [],
  env: pairs(fields.env),
  cwd: fields.cwd ?? "",
  exclude: fields.targets?.exclude ?? [],
});

/** What a file says beyond the form: the settings of single agents, kept letter by letter. */
export interface Beyond {
  own: string;
  /** Comments elsewhere, which saving drops. */
  comments: boolean;
}
/** `null`: written in a way the form would lose something of. */
export function beyond(content: string): Beyond | null {
  if (/"""|'''/.test(content)) return null;
  let own = "";
  let inOwn = false;
  let top = true;
  let comments = false;
  for (const line of content.split(/(?<=\n)/)) {
    const header = /^\s*\[\[?\s*([^\]]+?)\s*\]\]?\s*(#[^]*)?$/.exec(line);
    if (header) {
      top = false;
      inOwn = /^(x|"x"|'x')\s*(\.|$)/.test(header[1]);
    } else if (top && /^\s*(x|"x"|'x')\s*[.=]/.test(line)) return null;
    if (inOwn) own += line;
    else if (/^\s*#/.test(line)) comments = true;
  }
  return { own, comments };
}

const quote = (text: string) =>
  JSON.stringify(text).replaceAll("\u007f", "\\u007f");
const key = (name: string) =>
  /^[A-Za-z0-9_-]+$/.test(name) ? name : quote(name);
export const valueOf = ({ value, secret, bearer }: Pair) =>
  secret === null ? value : `${bearer ? "Bearer " : ""}\${secret:${secret}}`;
const table = (name: string, list: Pair[]) =>
  list.length
    ? `\n[${name}]\n${list.map((p) => `${key(p.name.trim())} = ${quote(valueOf(p))}\n`).join("")}`
    : "";
/** The file of a connection. JSON strings and lists of strings are TOML too. */
export function toFile(form: Form, own = ""): string {
  const { transport } = form;
  const line = (name: string, value: string) =>
    value ? `${name} = ${quote(value)}\n` : "";
  const http = transport === "http";
  return (
    line("description", form.description.trim()) +
    line("transport", transport) +
    (http
      ? line("url", form.url.trim()) + table("headers", form.headers)
      : line("command", form.command.trim()) +
        (form.args.length
          ? `args = [${form.args.map(quote).join(", ")}]\n`
          : "") +
        line("cwd", form.cwd.trim()) +
        table("env", form.env)) +
    (form.exclude.length
      ? `\n[targets]\nexclude = [${form.exclude.map(quote).join(", ")}]\n`
      : "") +
    (own && `\n${own.trim()}\n`)
  );
}

/** The field the service refused, and why in its words; it never repeats what was typed. */
export interface Refused {
  /** `url`, `headers.Authorization`, or `headers` when the name is not one to repeat. */
  field: string;
  why: string;
}
export function refused(error: unknown): Refused | null {
  if (!(error instanceof ServiceError) || error.code !== "invalid_format_v1")
    return null;
  const { field, path } = error.details;
  if (typeof field !== "string") return null;
  const why = [`${path}: `, `${field}：`].reduce(
    (text, start) => (text.startsWith(start) ? text.slice(start.length) : text),
    error.message,
  );
  return { field, why };
}

/** Names whose value the library only takes as a secret, as format v1 decides it. */
const sensitive = (name: string) =>
  /TOKEN|KEY|SECRET|PASSWORD|AUTH/i.test(name);

/** What has to be put right before the service is asked; empty when nothing. */
export function problems(form: Form): string[] {
  const found: string[] = [];
  const http = form.transport === "http";
  if (http) found.push(...addressProblems(form.url.trim()));
  else if (!form.command.trim()) found.push("填上启动命令。");
  const what = http ? "请求头" : "环境变量";
  const list = http ? form.headers : form.env;
  const seen = new Set<string>();
  for (const pair of list) {
    const name = pair.name.trim();
    if (!name) {
      found.push(`有一个${what}没填名字。`);
      continue;
    }
    const same = http ? name.toLowerCase() : name;
    if (seen.has(same)) found.push(`${what}「${name}」写了两次。`);
    seen.add(same);
    if (pair.secret === "") found.push(`给「${name}」选一个密钥。`);
    if (pair.secret === null && sensitive(name))
      found.push(`「${name}」要用密钥，不能把内容直接写在这里。`);
  }
  return found;
}
function addressProblems(address: string): string[] {
  if (!address) return ["填上地址。"];
  let url: URL;
  try {
    url = new URL(address);
  } catch {
    return ["地址写得不对，要以 https:// 或 http:// 开头。"];
  }
  if (!["http:", "https:"].includes(url.protocol))
    return ["地址要以 https:// 或 http:// 开头。"];
  if (url.username || url.password)
    return ["地址里不能带账号和密码。改用请求头，再选一个密钥。"];
  if (address.includes("#")) return ["地址里不能有 # 和它后面的部分。"];
  return [...url.searchParams]
    .filter(([name, value]) => sensitive(name) && !REF.test(value))
    .map(([name]) => `地址里的「${name}」像是密钥。改用请求头，再选一个密钥。`);
}

const secretsIn = (form: Form): string[] =>
  form.transport === "http"
    ? [
        ...form.headers.map(valueOf),
        ...[...form.url.matchAll(/\$\{secret:[^}]+\}/g)].map(([m]) => m),
      ].flatMap(named)
    : form.env.map(valueOf).flatMap(named);
const named = (value: string) =>
  [...value.matchAll(/\$\{secret:([^}]+)\}/g)].map(([, id]) => id);
/** Where the connection leads: an address, or a program with its arguments. */
export const destination = (form: Form) =>
  form.transport === "http"
    ? form.url.trim()
    : [form.command.trim(), ...form.args].join(" ").trim();
/** Secrets the connection had already and that go somewhere else now. */
export function redirected(before: Form, after: Form): string[] {
  if (
    before.transport === after.transport &&
    destination(before) === destination(after)
  )
    return [];
  const had = new Set(secretsIn(before));
  return [...new Set(secretsIn(after))].filter((id) => had.has(id));
}

/** Whether the form can write this connection without losing anything of it. */
export function editable({ content, fields }: Entry) {
  const more = typeof content === "string" && beyond(content);
  const { args, x } = (fields ?? {}) as ConnectionFields;
  return (
    !!more &&
    !args?.some((arg) => arg.includes("\n")) &&
    Object.keys(x ?? {}).every((agent) => more.own.includes(agent))
  );
}
