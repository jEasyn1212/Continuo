/** Entries that one change of library code stopped: one question, all of them or some. */
export interface CodeChange {
  /** Handed to `sync.decide` as they are; `version` is the one of the row in `held`. */
  items: { item: string; version?: string }[];
  connections: string[];
  skills: string[];
  targets: string[];
  /** Those a connection names come first; `total` counts also what is not listed. */
  files: { total: number; paths: string[] };
}
interface Entry {
  item: string;
  /** What accepting it accepts too. */
  with?: string[];
}

/** The entries, put together as they are decided: with one answer for each group. */
export function together(
  entries: Entry[],
  changes: CodeChange[] | null = [],
): string[][] {
  const group = new Map(entries.map(({ item }) => [item, [item]]));
  const join = (items: string[]) => {
    const all = new Set(items.flatMap((item) => group.get(item) ?? []));
    for (const item of all) group.set(item, [...all]);
  };
  for (const change of changes ?? []) join(change.items.map((i) => i.item));
  for (const { item, with: others = [] } of entries) join([item, ...others]);
  const first = (item: string) => group.get(item)![0] === item;
  return [...group].filter(([item]) => first(item)).map(([, items]) => items);
}
/** How many times somebody has to decide until none of `entries` waits. */
export const decisions = (...given: Parameters<typeof together>) =>
  together(...given).length;

/** The changes of code that stopped any of `items`. */
export const changesOf = (
  changes: CodeChange[] | null | undefined,
  items: string[],
) =>
  changes?.filter((c) => c.items.some(({ item }) => items.includes(item))) ??
  [];
