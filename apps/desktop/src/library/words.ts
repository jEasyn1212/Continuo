import type { IconName } from "../common";
import type { Class, Kind, Reason, Row, Use } from "./types";

export const KINDS: Record<Kind, { name: string; icon: IconName }> = {
  note: { name: "文字", icon: "note" },
  skill: { name: "技能", icon: "skill" },
  mcp: { name: "MCP 连接", icon: "mcp" },
};
export const USES: Record<Use, string> = {
  always: "常驻",
  on_demand: "按需",
  manual: "手动",
  skill: "已安装",
  mcp: "已配置",
};
/** What happens to a landing once the edit is in the library. */
export const CLASSES: Record<Class, string> = {
  auto: "会自动写入",
  confirm: "先等你在同步页确认",
  ask: "会先问你",
  pause: "暂时不会写入",
};

/** Effect kinds as core names them (`EffectKind::label`). */
export const EFFECTS: Record<string, string> = {
  dynamic_command: "会运行的命令",
  external_reference: "引用外部文件",
  tool_permission: "工具权限",
  executable_bit: "可执行标记",
  executable_content: "可执行内容",
  mcp_connection: "MCP 连接",
  secret_destination: "凭据去向",
  deletion: "删除",
  layout_change: "布局",
  visibility_expansion: "可见范围",
  takeover: "接管",
};
const REASONS: Record<string, string> = {
  off: "这台电脑关掉了自动写入",
  pinned: "这台电脑上撤回过它",
  hand_edit: "原生文件被手改过",
  double_edit: "两台设备都改过它",
  layout: "这个落点还没应用过，或者刚变过",
  not_granted: "用到的密钥还没放行",
  no_answer: "这次没有问到 agent 的版本，再同步一次就好",
  unisolated: "现在没法单独留住旧版本",
  shared: "别的落点也在用同一份，要一起确认",
  summary: "有一批离线改动等你先看",
};
export const reasonText = ({ reason, kind }: Reason) =>
  reason === "effect"
    ? `涉及${EFFECTS[kind ?? ""] ?? "判断不了的影响"}`
    : (REASONS[reason] ?? "需要你看一眼");

/** `target:slot:id`, where a target may hold `/` but never `:`. */
export function item(text: string) {
  const [target, slot, id] = text.split(":");
  return { target, use: slot as Use, id };
}
export const isEntry = (row: Row): row is Row & { kind: Kind } =>
  row.kind in KINDS;

/** Entry IDs, as format v1 allows them. */
export const validId = (id: string) =>
  id.length <= 64 && /^[a-z][a-z0-9]*(-[a-z0-9]+)*$/.test(id);

/** The settings on top of a text (between the `---` lines) and what follows them. */
export function split(text: string): { meta: string; body: string } {
  const found = SETTINGS.exec(text);
  return found
    ? { meta: found[2], body: text.slice(found[0].length) }
    : { meta: "", body: text };
}
/** The text with other settings or another body; everything else stays byte for byte. */
export function join(text: string, meta: string, body: string): string {
  if (!meta) return body;
  const [, open = "---\n", , close = "\n---\n"] = SETTINGS.exec(text) ?? [];
  return open + meta + close + body;
}
const SETTINGS = /^(---\r?\n)([\s\S]*?)(\r?\n---(?:\r?\n|$))/;

/**
 * A set file from its parsed fields. JSON strings and lists of strings are TOML too, and the
 * service stores a set in its own fixed form anyway.
 */
export function setFile(fields: SetFields): string {
  const lines = fields.title ? [`title = ${JSON.stringify(fields.title)}`] : [];
  for (const key of ["always", "manual", "skills", "mcp"] as const)
    if (fields[key]?.length)
      lines.push(`${key} = ${JSON.stringify(fields[key])}`);
  if (fields.on_demand?.length)
    lines.push(
      `on_demand = [${fields.on_demand
        .map(
          (d) =>
            `{ note = ${JSON.stringify(d.note)}${d.when ? `, when = ${JSON.stringify(d.when)}` : ""} }`,
        )
        .join(", ")}]`,
    );
  return lines.join("\n") + "\n";
}
export interface SetFields {
  title?: string;
  always?: string[];
  on_demand?: { note: string; when?: string }[];
  manual?: string[];
  skills?: string[];
  mcp?: string[];
}
/** The set without this entry. */
export function without(set: SetFields, kind: Kind, id: string): SetFields {
  const drop = (list?: string[]) => list?.filter((other) => other !== id);
  if (kind === "skill") return { ...set, skills: drop(set.skills) };
  if (kind === "mcp") return { ...set, mcp: drop(set.mcp) };
  return {
    ...set,
    always: drop(set.always),
    manual: drop(set.manual),
    on_demand: set.on_demand?.filter((d) => d.note !== id),
  };
}
/** The set with this entry in one place only. */
export function including(
  set: SetFields,
  kind: Kind,
  id: string,
  use: Use,
  when: string,
): SetFields {
  const rest = without(set, kind, id);
  const add = (list?: string[]) => [...(list ?? []), id];
  if (kind === "skill") return { ...rest, skills: add(rest.skills) };
  if (kind === "mcp") return { ...rest, mcp: add(rest.mcp) };
  if (use === "manual") return { ...rest, manual: add(rest.manual) };
  if (use === "on_demand")
    return {
      ...rest,
      on_demand: [
        ...(rest.on_demand ?? []),
        { note: id, when: when.trim() || undefined },
      ],
    };
  return { ...rest, always: add(rest.always) };
}
