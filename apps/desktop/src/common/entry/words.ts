import type { Kind, Row, Use } from "./types";

export const isEntry = (row: Row): row is Row & { kind: Kind } =>
  ["note", "skill", "mcp"].includes(row.kind);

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
