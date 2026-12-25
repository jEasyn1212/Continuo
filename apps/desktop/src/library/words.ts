import {
  asksAfterwards,
  BY_HAND,
  effectName,
  type IconName,
  waitsForAgent,
} from "../common";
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

const REASONS: Record<string, string> = {
  off: "这台电脑关掉了自动写入",
  pinned: "这台电脑上撤回过它",
  own: "那个位置上有 agent 自己的内容，先不动它",
  hand_edit: "原生文件被手改过",
  double_edit: "两台设备都改过它",
  layout: "这个落点还没应用过，或者刚变过",
  not_granted: "用到的密钥还没放行",
  no_answer: "这次没有问到 agent 的版本",
  version_unknown: "认不出 agent 的版本",
  version_unsupported: "不支持 agent 现在的版本",
  unreadable: "SKILL.md 的开头读不了，先不写它，agent 里现有的那份不动",
  ...BY_HAND,
  unisolated: "现在没法单独留住旧版本",
  shared: "别的落点也在用同一份，要一起确认",
  order: "文字的先后变了，会让其中某一行开始起作用",
  summary: "有一批离线改动等你先看",
};
export const reasonText = ({ reason, kind }: Reason) =>
  reason === "effect"
    ? `涉及${effectName(kind ?? "")}`
    : (REASONS[reason] ?? "需要你看一眼");
/** All of a landing; what comes after a version is known depends on the others. */
export function reasonTexts(reasons: Reason[]): string[] {
  const then = asksAfterwards({ reasons })
    ? "版本对了以后会先问你"
    : "版本对了以后，同步时自动写入";
  const texts = reasons.map((one) =>
    waitsForAgent({ reasons: [one] })
      ? `${reasonText(one)}，${then}`
      : reasonText(one),
  );
  return [...new Set(texts)];
}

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

/** A set as `library.read` parses it and `library.write` takes it back. */
export interface SetFields {
  title?: string;
  always?: string[];
  on_demand?: { note: string; when?: string }[];
  manual?: string[];
  skills?: string[];
  mcp?: string[];
  /** Entries that only these agents get, by kind. */
  only?: Partial<Record<Limited, Record<string, string[]>>>;
}
type Limited = "notes" | "skills" | "mcp";
const LIMITED: Record<Kind, Limited> = {
  note: "notes",
  skill: "skills",
  mcp: "mcp",
};
/** The set with this entry only for these agents; `null`: for every agent. */
export function limited(
  set: SetFields,
  kind: Kind,
  id: string,
  agents: string[] | null,
): SetFields {
  const key = LIMITED[kind];
  const entries = { ...set.only?.[key] };
  if (agents) entries[id] = agents;
  else delete entries[id];
  return { ...set, only: { ...set.only, [key]: entries } };
}
/** The set without this entry. The service drops the agents it was limited to. */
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
