/*
 * 「给谁用」：界面上是一格一格的配置，库里是「组合」（sets/*.toml）加「只给哪几家」。这里在两边换算，
 * 只有纯计算，没有界面。组合这个词不在界面上出现。
 */
import type { Kind, Row, Use } from "../library/types";
import { including, limited, without, type SetFields } from "../library/words";

/** 一份配置：一家 agent 在这台电脑上的一处落点。 */
export interface Config {
  id: string;
  agent: string;
  /** 它除了共用的那份，还读哪一份组合；`null`：只读共用的，界面上叫「默认」。 */
  set: string | null;
  /** 「工作」「个人」「默认」；这一家只有一份时是空的。 */
  use: string;
  /** 「Claude Code · 工作」 */
  name: string;
  /** 这台电脑停用了它，什么都不写。 */
  off?: boolean;
}
/** 格子里的一格：同一家、同一种用途。通常就是一份配置。 */
export interface Cell {
  id: string;
  agent: string;
  set: string | null;
  configs: string[];
}
export interface Grid {
  /** 共用的那一份组合。放进它，就是给每一份配置。 */
  common: string;
  agents: string[];
  columns: { set: string | null; title: string }[];
  cells: Cell[];
}
export type Given = ReadonlySet<string>;

const DEFAULT = "默认";
export const cellId = (agent: string, set: string | null) =>
  `${agent}:${set ?? ""}`;

export function gridOf(
  all: Config[],
  common: string,
  titleOf: (set: string) => string,
): Grid {
  const configs = all.filter((c) => !c.off);
  const cells = new Map<string, Cell>();
  for (const { id, agent, set } of configs) {
    const key = cellId(agent, set);
    const cell = cells.get(key) ?? { id: key, agent, set, configs: [] };
    cell.configs.push(id);
    cells.set(key, cell);
  }
  const sets = [...new Set(configs.map((c) => c.set))].sort(
    (a, b) => Number(a !== null) - Number(b !== null),
  );
  return {
    common,
    agents: [...new Set(configs.map((c) => c.agent))],
    columns: sets.map((set) => ({
      set,
      title: set === null ? DEFAULT : titleOf(set),
    })),
    cells: [...cells.values()],
  };
}
const cellsOf = (grid: Grid, agent: string) =>
  grid.cells.filter((c) => c.agent === agent);

type Used = Pick<Row, "sets">;
/** 库里现在是怎么放的，换成一格一格。「手动」的没给任何 agent。 */
export function givenCells(grid: Grid, row: Used): Set<string> {
  const through = (set: string, agent: string) =>
    row.sets.some(
      (s) =>
        s.id === set &&
        s.use !== "manual" &&
        (!s.only || s.only.includes(agent)),
    );
  return new Set(
    grid.cells
      .filter(
        ({ agent, set }) =>
          through(grid.common, agent) || (set !== null && through(set, agent)),
      )
      .map((c) => c.id),
  );
}
export const configsIn = (grid: Grid, given: Given) =>
  grid.cells.filter((c) => given.has(c.id)).flatMap((c) => c.configs);

/**
 * 点一格、一行或一列。后端只有「共用的给全家」和「某种用途单独给」两种放法，所以勾上「默认」会带上
 * 这一家的每一份，去掉其中一份就去掉「默认」：做不到的组合点不出来。
 */
export function toggled(grid: Grid, given: Given, ids: string[]): Set<string> {
  const next = new Set(given);
  const on = !ids.every((id) => given.has(id));
  for (const id of ids) {
    const cell = grid.cells.find((c) => c.id === id);
    if (!cell) continue;
    const base = cellId(cell.agent, null);
    if (on && cell.set === null)
      for (const c of cellsOf(grid, cell.agent)) next.add(c.id);
    else if (on) next.add(id);
    else {
      next.delete(id);
      next.delete(base);
    }
  }
  return next;
}

/** 一份组合要改成什么样。`place` 是 `null`：从里面拿掉。 */
export interface SetChange {
  set: string;
  place: { use: Use; when: string; only: string[] | null } | null;
}
export interface Wanted {
  given: Given;
  /** 只有提示词能选；技能和连接写 `skill`、`mcp`。 */
  use: Use;
  when: string;
  /** 这台电脑没用到的那几份组合：放进哪几份。不写就都不动。 */
  others?: ReadonlySet<string>;
}
const same = (a: string[] | null, b: string[] | null) =>
  a === b ||
  (!!a && !!b && a.length === b.length && a.every((x) => b.includes(x)));

/**
 * 要改哪几份组合。一份就是一次保存、一次确认，所以在能做到的放法里挑改得最少的；一样少就挑放进共用的，
 * 这样以后新加的用途也会有。没有要改的就是空的。
 */
export function planSets(grid: Grid, row: Used, wanted: Wanted): SetChange[] {
  const { given, use, when } = wanted;
  // 每一家有一种或两种放法：整家放进共用的，或者按用途一份一份放。
  const ways = grid.agents.map((agent) => {
    const all = cellsOf(grid, agent);
    const on = all.filter((c) => given.has(c.id));
    if (!on.length) return [[]];
    const each = on.flatMap((c) => c.set ?? []);
    return [
      ...(on.length === all.length ? [[grid.common]] : []),
      ...(each.length === on.length ? [each] : []),
    ];
  });
  const elsewhere = row.sets.filter(
    (s) => s.id !== grid.common && !grid.columns.some((c) => c.set === s.id),
  );
  const others = wanted.others ?? new Set(elsewhere.map((s) => s.id));
  let best: SetChange[] | null = null;
  for (const way of product(ways)) {
    const found: SetChange[] = [];
    const sets = new Set([
      ...row.sets.map((s) => s.id),
      ...way.flat(),
      ...others,
    ]);
    for (const set of sets) {
      const old = row.sets.find((s) => s.id === set);
      // 「自己复制着用」的本来就没给谁，还是谁都不给时不用动。
      if (old?.use === "manual" && !given.size && !wanted.others) continue;
      const here =
        set === grid.common || grid.columns.some((c) => c.set === set);
      const place = here
        ? placeIn(set, old?.only ?? null)
        : others.has(set)
          ? { use, when, only: old?.only ?? null }
          : null;
      const kept =
        old && place
          ? old.use === place.use &&
            (place.use !== "on_demand" || (old.when ?? "") === place.when) &&
            same(old.only ?? null, place.only)
          : !old && !place;
      if (!kept) found.push({ set, place });
    }
    if (!best || found.length < best.length) best = found;

    function placeIn(set: string, only: string[] | null) {
      const reach = grid.agents.filter(
        (agent) =>
          set === grid.common ||
          grid.cells.some((c) => c.id === cellId(agent, set)),
      );
      const picked = grid.agents.filter((_, i) => way[i].includes(set));
      // 只在别的电脑上有的那几家，这里看不见，也不替人改。
      const away = only?.filter((agent) => !reach.includes(agent)) ?? [];
      if (!picked.length && !away.length) return null;
      if (only && same(only, [...picked, ...away])) return { use, when, only };
      return {
        use,
        when,
        only: picked.length === reach.length ? null : [...picked, ...away],
      };
    }
  }
  return (best ?? []).sort((a, b) => taken(a) - taken(b));

  // 一份一份存，所以先给、后拿：中间那一刻也没有谁少读到什么。
  function taken({ set, place }: SetChange) {
    if (!place) return 2;
    const old = row.sets.find((s) => s.id === set);
    const now = place.only;
    return Number(
      !!old && !!now && (old.only?.some((a) => !now.includes(a)) ?? true),
    );
  }
}
function product<T>(lists: T[][]): T[][] {
  return lists.reduce<T[][]>(
    (all, list) => all.flatMap((head) => list.map((one) => [...head, one])),
    [[]],
  );
}

/** 组合改了以后的全部内容，交给 `library.write`。没动到的地方一个字不变。 */
export function fieldsAfter(
  fields: SetFields,
  kind: Kind,
  id: string,
  { place }: SetChange,
): SetFields {
  if (!place) return without(fields, kind, id);
  return limited(
    including(fields, kind, id, place.use, place.when),
    kind,
    id,
    place.use === "manual" ? null : place.only,
  );
}

/** 「给工作的 Claude Code、Codex」。`agentName` 由调用的地方给，免得这里碰界面。 */
export function givenText(
  grid: Grid,
  given: Given,
  agentName: (agent: string) => string,
): string {
  const on = grid.cells.filter((c) => given.has(c.id));
  const total = grid.cells.length;
  if (!on.length) return "没给 agent";
  if (on.length === total)
    return total > 1
      ? `给全部 ${configsIn(grid, given).length} 份配置`
      : `给 ${agentName(on[0].agent)}`;
  const names = (cells: Cell[]) =>
    [...new Set(cells.map((c) => agentName(c.agent)))].join("、");
  // 只有一种用途：「给工作的 …」。
  const uses = new Set(on.map((c) => c.set));
  const title = (set: string | null) =>
    grid.columns.find((c) => c.set === set)!.title;
  if (uses.size === 1 && grid.columns.length > 1 && !uses.has(null))
    return `给${title(on[0].set)}的 ${names(on)}`;
  // 每一家要么全给要么不给：「给 Claude Code、Codex」。
  const whole = grid.agents.filter((a) =>
    cellsOf(grid, a).every((c) => given.has(c.id)),
  );
  const partly = on.filter((c) => !whole.includes(c.agent));
  if (!partly.length) return `给 ${names(on)}`;
  return `给 ${[
    ...whole.map(agentName),
    ...grid.agents
      .filter((a) => partly.some((c) => c.agent === a))
      .map(
        (a) =>
          `${agentName(a)}（${partly
            .filter((c) => c.agent === a)
            .map((c) => title(c.set))
            .join("、")}）`,
      ),
  ].join("、")}`;
}

/**
 * 还没读到这台电脑有哪几份配置时，先照列表自己画个大概，只给列表分组用：每一份不是共用的组合算一种
 * 用途，每一家都有。真的读到以后，分出来的通常一样，行不会跳。没记住几种用途谁先谁后时是
 * `undefined`：先别画，等读到。
 */
export function sketchOf(
  sets: Pick<Row, "id" | "common" | "layouts">[],
  rows: Pick<Row, "sets">[],
  layout: string | undefined,
  titleOf: (set: string) => string,
  /** 上次读到时，几种用途是怎么排的。 */
  order: string[] = [],
): Grid | null | undefined {
  const common = sets.find((s) => s.common)?.id;
  if (!common) return null;
  const uses = sets.filter(
    (s) =>
      !s.common && (layout ? s.layouts.includes(layout) : s.layouts.length > 0),
  );
  if (uses.length > 1 && uses.some((s) => !order.includes(s.id)))
    return undefined;
  uses.sort((a, b) => order.indexOf(a.id) - order.indexOf(b.id));
  const agents = new Set(
    rows.flatMap((row) => row.sets.flatMap((s) => s.only ?? [])),
  );
  return gridOf(
    [...(agents.size ? agents : ["*"])].flatMap((agent) =>
      (uses.length ? uses.map((s) => s.id) : [null]).map((set) => ({
        ...{ id: cellId(agent, set), agent, set },
        ...{ use: "", name: "" },
      })),
    ),
    common,
    titleOf,
  );
}

export interface GroupOf<T> {
  id: string;
  title: string;
  rows: T[];
}
/** 列表按给谁用分组：都用的在前，再是只有一种用途用的，最后是没给 agent 的。空的组不出现。 */
export function groupsOf<T extends Pick<Row, "sets" | "required_by">>(
  grid: Grid | null,
  rows: T[],
): GroupOf<T>[] {
  if (!grid) return rows.length ? [{ id: "all", title: "全部", rows }] : [];
  const named = grid.columns.filter((c) => c.set !== null);
  const list = (columns: Grid["columns"]) =>
    columns.map((c) => c.title).join("、");
  const both =
    named.length === 2
      ? `${named[0].title}和${named[1].title}都用`
      : named.length > 2
        ? `${list(named)}都用`
        : "给了 agent";
  const groups = new Map<string, GroupOf<T> & { rank: number }>();
  for (const row of rows) {
    const given = givenCells(grid, row);
    const uses = grid.columns.filter((c) =>
      grid.cells.some((cell) => cell.set === c.set && given.has(cell.id)),
    );
    const [id, title, rank] = (() => {
      if (!uses.length) {
        if (row.required_by?.length) return ["with", "跟着别的技能装", 200];
        const away = row.sets.some(
          (s) =>
            s.use !== "manual" && !grid.columns.some((c) => c.set === s.id),
        );
        return away
          ? (["away", "只在别的电脑用", 300] as const)
          : (["none", "没给 agent", 400] as const);
      }
      if (uses[0].set === null || uses.length === named.length)
        return ["both", both, 0] as const;
      // 用途少的在后：先「工作、个人」，再「只在工作」。
      const at = grid.columns.indexOf(uses[0]);
      return [
        uses.map((c) => c.set).join(),
        `只在${list(uses)}用`,
        100 - uses.length * 10 + at,
      ] as const;
    })();
    const group = groups.get(id) ?? { id, title, rank, rows: [] };
    group.rows.push(row);
    groups.set(id, group);
  }
  return [...groups.values()].sort((a, b) => a.rank - b.rank);
}
