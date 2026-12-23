import type { Effect, Item, Kind, TakeoverPlan } from "./types";
import type { Dependent } from "./progress";

export const KINDS: Record<Kind, string> = {
  note: "文字",
  skill: "技能",
  mcp: "MCP 连接",
};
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
const EFFECTS: Record<string, string> = {
  dynamic_command: "会运行命令",
  external_reference: "引用外部文件",
  tool_permission: "改工具权限",
  executable_bit: "带可执行文件",
  executable_content: "带可执行内容",
};
export const effectNames = (effects: Effect[]) => [
  ...new Set(effects.flatMap((e) => EFFECTS[e.kind] ?? [])),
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
export const takeoverDependents = (plan: TakeoverPlan) =>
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
