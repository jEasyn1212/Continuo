/** Entries that one change of library code stopped: one question, all of them or some. */
export interface CodeChange {
  /**
   * Handed to `sync.decide` as they are; `version` is the one of the row in `held`. `more`: that
   * row waits for something besides the code too.
   */
  items: { item: string; version?: string; more?: boolean }[];
  /** Those of `items` that run the very same copy of the code: one answer for each group. */
  together: string[][];
  connections: string[];
  skills: string[];
  targets: string[];
  /** Those a connection names come first; `total` counts also what is not listed. */
  files: { total: number; paths: string[] };
}
/** A change that was turned down or undone here: what is named goes on with the old code. */
export interface Declined extends CodeChange {
  at: number;
  by: "revoke" | "undo";
  /** The apply record that was undone. */
  record: string | null;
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

/** The change with only these of its entries, and who loads the code among them. */
export function within(change: CodeChange, some: string[]): CodeChange {
  const items = change.items.filter(({ item }) => some.includes(item));
  const has = (part: string) =>
    items.some(({ item }) => `:${item}:`.includes(`:${part}:`));
  return {
    ...change,
    items,
    together: change.together.filter((g) => g.every((i) => some.includes(i))),
    connections: change.connections.filter((id) => has(`mcp:${id}`)),
    skills: change.skills.filter((id) => has(`skill:${id}`)),
    targets: change.targets.filter((id) =>
      items.some(({ item }) => item.startsWith(`${id}:`)),
    ),
  };
}

/** What can be answered by itself: each group that goes together, and every other entry. */
export function separable({ items, together: tied }: CodeChange): string[][] {
  const bound = new Set(tied.flat());
  const free = items.filter(({ item }) => !bound.has(item));
  return [...tied, ...free.map(({ item }) => [item])];
}

/** The changes of code that stopped any of `items`. */
export const changesOf = <T extends Pick<CodeChange, "items">>(
  changes: T[] | null | undefined,
  items: string[],
) =>
  changes?.filter((c) => c.items.some(({ item }) => items.includes(item))) ??
  [];
