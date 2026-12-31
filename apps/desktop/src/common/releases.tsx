import { useEffect, useRef, useState } from "react";
import { useNames, useTitle } from "./agents";
import { useConnection } from "./connection";
import { LinksInTheWay, StaysBack } from "./held";
import { type LocalProgram, type Programs } from "./ReleaseProgram";
import type { LocalStatus } from "./saveStates";
import { useShell } from "./shell";

/** One connection in the file it is written to; `target` and `entry` are what
 * `secret.grant_again` takes. */
export interface ReleaseRow {
  target: string;
  /** Other landings that read the same place. */
  with: string[];
  entry: string;
  /** The secrets the connection uses. */
  ids: string[];
  /** Why it is here, in words. */
  message: string;
  /** Which program or address the secrets go to, and where they are written. `null`: nobody can
   * tell now. */
  to?: string | null;
  /** The program it starts; none where it leads to an address. */
  program?: LocalProgram | null;
  writes?: string[] | null;
  /** Those of `with` who do not have the connection. */
  only_read?: string[] | null;
  /** Agents that read the file through a link of their own, in words. */
  beside?: string[] | null;
}
/** The part of `secret.list` this is about. */
export interface Releasable {
  uses?: {
    id: string;
    target: string;
    entry?: string;
    with?: string[];
    program?: LocalProgram | null;
  }[];
  /** Releases that no longer hold and can be renewed with one confirmation. `new_value`: `null`
   * where nobody compared the values yet; the confirmation does. */
  again?: (ReleaseRow & { new_value: boolean | null })[];
  /** Those that can only be renewed one by one. */
  alone?: ReleaseRow[];
  /** No release is in the file. `before`: there was one, and it only left with its landing. */
  first?: (ReleaseRow & { before: boolean })[];
  /** Nothing can be told before the next sync. */
  sync_first?: boolean;
  /** Nothing can be told while the library's folder stays at an earlier version, and a sync by
   * itself does not move it: as in `local.status`. */
  held_back?: LocalStatus["held_back"];
}
/** `secret.grant_again`: one row for each place, and only those that say so were written. */
export interface Released {
  results: {
    target: string;
    entry: string;
    ids?: string[];
    targets?: string[];
    status: "已放行" | "待配置";
    message?: string;
  }[];
}

const placeOf = ({ target, entry }: ReleaseRow) => `${target}\0${entry}`;
/** Each place as it was last on screen: everything it said, and whether it was ticked. */
type Looked = ReadonlyMap<string, { said: string; on: boolean }>;
/** All of the row, so that nothing it says can become another without being ticked again. */
const saidBy = (row: ReleaseRow, programs: Programs) =>
  JSON.stringify([row, programs.pathOf(row)]);

export const releaseItems = (rows: ReleaseRow[], programs: Programs) => ({
  items: rows.map((row) => ({
    ...{ target: row.target, entry: row.entry },
    ...programs.params(row),
  })),
});

/** The choices that were made with these rows are what is in use now. */
export const settle = (
  rows: ReleaseRow[],
  { results }: Released,
  programs: Programs,
) =>
  rows
    .filter((row) =>
      results.some(
        (r) =>
          r.target === row.target &&
          r.entry === row.entry &&
          r.status === "已放行",
      ),
    )
    .forEach((row) => programs.choose(row, null));

/** How a batch ended: how many were written, and for each other one why not. */
export function useReleased() {
  const title = useTitle();
  const nameOf = useNames();
  return ({ results }: Released, again = false) => {
    const failed = results.filter((row) => row.status !== "已放行");
    const done = results.length - failed.length;
    return {
      text: done
        ? `${again ? "重新允许" : "允许"}了 ${done} 条，已经写进配置文件。在 agent 里开一个新会话就能用。`
        : "一条都没有允许。",
      failed: failed.map(
        (row) =>
          `${(row.targets?.length ? row.targets : [row.target]).map(title).join("、")} 的 ${nameOf("mcp", row.entry)}：${row.message ?? "没有写进去"}`,
      ),
    };
  };
}

/**
 * Nothing about a release can be told while the library here is not the published one: why it is
 * not, and the step that changes that.
 */
export function BeforeReleases({
  list: { sync_first, held_back },
  busy,
  sync,
}: {
  list: Releasable;
  busy: boolean;
  sync: () => void;
}) {
  const { can } = useConnection();
  const { openPage } = useShell();
  if (held_back) {
    const again = can("sync.run") === "ready" && (
      <button type="button" disabled={busy} onClick={sync}>
        处理好了，再同步一次
      </button>
    );
    const [item] = held_back.items;
    return (
      <>
        <StaysBack back={held_back}>
          {item ? (
            <button type="button" onClick={() => openPage("todo", item)}>
              去「待处理」
            </button>
          ) : (
            again
          )}
        </StaysBack>
        <LinksInTheWay status={{ held_back, targets: [] }} action={again} />
      </>
    );
  }
  if (!sync_first) return null;
  return (
    <div className="notice" role="status" aria-label="先同步再允许">
      <p>
        这台电脑上有改动还没同步，现在说不准哪些连接能用密钥。
        {can("sync.run") === "ready"
          ? "先同步一次，再回来允许。"
          : "先在 Continuo App 里同步一次，再回来允许。"}
      </p>
      {can("sync.run") === "ready" && (
        <div className="actions">
          <button
            type="button"
            className="primary"
            disabled={busy}
            onClick={sync}
          >
            先同步
          </button>
        </div>
      )}
    </div>
  );
}

/**
 * Which connections are ticked. A place is ticked by itself only at the first look, and only when
 * it was released before; whatever it says later has to be ticked again. `all` goes on the box
 * that ticks them all; `renews`: everything ticked was released before.
 */
export function useReleaseSelection(list: Releasable, programs: Programs) {
  const { again = [], first = [] } = list;
  const [looked, setLooked] = useState<Looked>(new Map());
  const rows = [
    ...again.map((row) => ({
      row,
      tick: true,
      unsure: row.new_value === null,
    })),
    ...first.map((row) => ({ row, tick: row.before, unsure: false })),
  ];
  // Only the first look at a place ticks it by itself.
  const on = ({ row, tick }: (typeof rows)[number]) => {
    if (!programs.ready(row)) return false;
    const last = looked.get(placeOf(row));
    return last ? last.on && last.said === saidBy(row, programs) : tick;
  };
  const picked = rows.filter(on);
  const open = rows.filter(({ row }) => programs.ready(row));
  const renews = picked.every(({ row }) => again.some((a) => a === row));
  const look = (item: (typeof rows)[number], ticked: boolean) =>
    [
      placeOf(item.row),
      { said: saidBy(item.row, programs), on: ticked },
    ] as const;
  const choose = (which: typeof rows, value: boolean) =>
    setLooked(new Map([...looked, ...which.map((item) => look(item, value))]));
  // While it is read again nothing is listed; a place that is gone then is forgotten.
  const read = !!(list.again || list.first);
  const now: Looked = new Map(rows.map((item) => look(item, on(item))));
  const same =
    now.size === looked.size &&
    [...now].every(([place, { said, on }]) => {
      const last = looked.get(place);
      return last?.said === said && last.on === on;
    });
  useEffect(() => {
    if (read && !same) setLooked(now);
  });
  const all = useRef<HTMLInputElement>(null);
  const some = picked.length > 0 && picked.length < open.length;
  useEffect(() => {
    if (all.current) all.current.indeterminate = some;
  }, [some]);
  return { rows, picked, open, on, choose, all, renews };
}
