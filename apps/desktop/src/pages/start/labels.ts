import {
  agentName,
  effectName,
  type Effect,
  type TakeoverPreview,
} from "../../common";
import type { Item, Kind, Landing } from "./types";
import type { Dependent } from "./progress";

export const KINDS: Record<Kind, string> = {
  note: "文字",
  skill: "技能",
  mcp: "MCP 连接",
};
/** What a set is for, in the words the two entries use. */
export const COMMON = "common";
const USES: Record<string, string> = { work: "工作", personal: "个人" };
export const useName = (set: string) => USES[set] ?? set;
export const setName = (set: string) =>
  set === COMMON ? "所有用途共用" : `只给${useName(set)}用`;
export const agentNames = (ids: string[]) => ids.map(agentName).join("、");

/** Why the service suggests this place, from what it rests on. */
export function suggestionText({
  suggestion,
  sources,
  pins,
}: Item): string | null {
  if (!suggestion) return null;
  const { set, only, basis } = suggestion;
  const found = agentNames([...new Set(sources.map((s) => s.agent))]);
  if (basis === "shared")
    return (pins?.length ?? 0) > 1
      ? `${found} 都在用，建议共用。`
      : `${found} 里内容相同，建议共用。`;
  if (basis === "one_agent")
    return `只在 ${found} 里有，建议只给 ${agentNames(only)}。`;
  return only.length
    ? `只在 ${found} 的「${useName(set)}」配置里有，建议只给它的${useName(set)}用。`
    : `来自 ${found} 的「${useName(set)}」配置，建议只给${useName(set)}用。`;
}

/** A place content is installed to, as people tell them apart; the ID only when they cannot. */
export function landingName(landing: Landing, all: Landing[]): string {
  const name = (l: Landing) =>
    `${agentName(l.agent)}${l.persona ? `（${useName(l.persona)}）` : ""}`;
  return all.filter((l) => name(l) === name(landing)).length > 1
    ? `${name(landing)} ${landing.id}`
    : name(landing);
}

/** `SkipReason` of core. */
export const SKIPS: Record<string, string> = {
  other_tool: "由别的工具管理，没有动",
  not_read: "账号、会话、记忆这类内容，从来不读",
  out_of_scope: "在勾选的目录之外",
  unsupported: "这一版还不支持",
  too_large: "文件太大",
  managed: "已经由 Continuo 管理",
  existing: "库里已经有一样的，不会重复导入",
};
/** Effects that deserve a look before they are let in. */
const LOOK = [
  "dynamic_command",
  "external_reference",
  "tool_permission",
  "executable_bit",
  "executable_content",
];
export const effectNames = (effects: Effect[]) => [
  ...new Set(
    effects.filter((e) => LOOK.includes(e.kind)).map((e) => effectName(e.kind)),
  ),
];
export const plural = (n: number, what: string) => `${n} ${what}`;

export const encryptable = (item: Item) =>
  item.kind !== "mcp" &&
  item.encryption_prompt !== null &&
  !item.sources.some((s) => s.origin === "vendor");

/**
 * Which connections of a landing wait for which secret. Core tells it only through the
 * `secret_destination` effect: the entry is the connection, the detail lists the secrets.
 */
export function dependents(
  effects: Effect[],
  landing: (path: string | undefined) => { target: string; agent: string }[],
): Dependent[] {
  return effects
    .filter((e) => e.kind === "secret_destination" && e.entry)
    .flatMap((e) =>
      (/\[([^\]]+)\]/.exec(e.detail)?.[1].split(",") ?? [])
        .map((secret) => secret.trim())
        .flatMap((secret) =>
          landing(e.path).map((l) => ({
            ...l,
            connection: e.entry!,
            secret,
          })),
        ),
    );
}
export const takeoverDependents = (plan: TakeoverPreview) =>
  merge(
    [],
    dependents(plan.effects, (path) =>
      plan.targets
        .filter((t) =>
          plan.resources.some(
            (r) => r.path === path && r.targets.includes(t.id),
          ),
        )
        .map((t) => ({ target: t.id, agent: t.agent })),
    ),
  );

export const dependentKey = (d: Dependent) =>
  `${d.target}/${d.connection}/${d.secret}`;
export function merge(old: Dependent[], more: Dependent[]): Dependent[] {
  const all = new Map([...old, ...more].map((d) => [dependentKey(d), d]));
  return all.size === old.length ? old : [...all.values()];
}
export const byConnection = (dependents: Dependent[]) => {
  const all = new Map<string, Set<string>>();
  for (const d of dependents)
    all.set(d.connection, (all.get(d.connection) ?? new Set()).add(d.target));
  return [...all].map(([c, agents]) => [c, [...agents]] as const);
};
