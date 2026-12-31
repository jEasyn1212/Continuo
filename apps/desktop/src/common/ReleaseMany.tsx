import { useEffect, useRef, useState } from "react";
import { useNames, useTitle } from "./agents";
import { useConnection } from "./connection";
import { LinksInTheWay, StaysBack } from "./held";
import { Said, secretName } from "./plain";
import {
  type LocalProgram,
  type Programs,
  ReleaseProgram,
} from "./ReleaseProgram";
import type { LocalStatus } from "./saveStates";
import { useShell } from "./shell";
import { oneLine } from "./visible";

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
        ? `${again ? "重新放行" : "放行"}了 ${done} 条，已经写进配置文件。在 agent 里开一个新会话就能用。`
        : "一条都没有放行。",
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
            <button
              type="button"
              onClick={() => openPage("sync", "waiting", item)}
            >
              去「等你处理」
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
    <div className="notice" role="status" aria-label="先同步再放行">
      <p>
        这台电脑上有改动还没同步，放行现在说不准。
        {can("sync.run") === "ready"
          ? "先同步一次，再回来放行。"
          : "先在 Continuo App 里同步一次，再回来放行。"}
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

/**
 * Connections that wait for a release. Each says what gets which secret, where it is written and
 * who can read it there; the ticked ones are released with one confirmation. Only what was
 * released before and says the same as then is ticked already.
 */
export function ReleaseMany({
  list,
  busy,
  release,
  alone: one,
  programs,
}: {
  list: Releasable;
  busy: boolean;
  programs: Programs;
  release: (rows: ReleaseRow[], again: boolean) => void;
  alone: (use: {
    id: string;
    target: string;
    entry: string;
    with?: string[];
    program?: LocalProgram | null;
  }) => void;
}) {
  const { again = [], alone = [], first = [] } = list;
  const title = useTitle();
  const nameOf = useNames();
  const { can } = useConnection();
  const { rows, picked, open, on, choose, all, renews } = useReleaseSelection(
    list,
    programs,
  );
  if (!rows.length && !alone.length) return null;
  const about = (row: ReleaseRow) => {
    const only = row.only_read ?? [];
    const users = [row.target, ...row.with.filter((id) => !only.includes(id))];
    return (
      <span>
        <strong>{nameOf("mcp", row.entry)}</strong>
        <small>{users.map(title).join("、")}</small>
        <small>
          密钥：
          {row.ids.map((id) => secretName(id, list.uses, nameOf)).join("、")}
        </small>
        {row.to && !row.program && <small>交给：{oneLine(row.to)}</small>}
        {row.writes?.map((where) => (
          <small key={where}>
            写到：
            <Said text={where} />
          </small>
        ))}
        {only.length > 0 && (
          <small>
            没有这条连接、但也读得到密钥：{only.map(title).join("、")}
          </small>
        )}
        {row.beside?.map((who) => (
          <small key={who}>
            <Said text={who} />
          </small>
        ))}
        <small>
          <Said text={row.message} />
        </small>
      </span>
    );
  };
  const program = (row: ReleaseRow) => (
    <ReleaseProgram
      of={row}
      name={nameOf("mcp", row.entry)}
      programs={programs}
      busy={busy}
    />
  );
  const lapsed = again.length + alone.length;
  const known = first.filter((row) => row.before).length;
  return (
    <section className="notice" aria-label="要放行的连接">
      <strong>
        {[
          lapsed && `有 ${lapsed} 条连接的放行失效了`,
          first.length && `有 ${first.length} 条连接还没有放行`,
        ]
          .filter(Boolean)
          .join("，")}
      </strong>
      {rows.length > 0 && can("secret.grant_again") === "ready" && (
        <>
          <p>
            {first.length > 0
              ? `逐条核对密钥交给谁、写到哪里，勾上的一次放行，只验证一次。${known > 0 ? "以前放行过、内容没变的已经勾上；" : ""}不勾的不会写。`
              : "核对一遍，勾上的可以一次重新放行。不想再给的，去掉勾就不会写。"}
          </p>
          {open.length > 1 && (
            <label className="release-all">
              <input
                ref={all}
                type="checkbox"
                checked={picked.length === open.length}
                disabled={busy}
                onChange={(event) => choose(open, event.target.checked)}
              />
              全选（{open.length} 条）
            </label>
          )}
          <ul className="rows release-many">
            {rows.map((item) => (
              <li key={placeOf(item.row)}>
                <label>
                  <input
                    type="checkbox"
                    checked={on(item)}
                    disabled={busy || !programs.ready(item.row)}
                    onChange={(event) => choose([item], event.target.checked)}
                  />
                  {about(item.row)}
                </label>
                {program(item.row)}
                {!programs.ready(item.row) && !programs.barred(item.row) && (
                  <span className="muted">定好交给哪个程序，才能勾上</span>
                )}
                {item.unsure && (
                  <span className="muted">换没换新值还没比过</span>
                )}
              </li>
            ))}
          </ul>
          {rows.some((item) => item.unsure) && (
            <p className="muted">
              这里不解开密钥，所以比不了；换过的，确认框里会写明。
            </p>
          )}
          <div className="actions">
            <button
              type="button"
              className="primary"
              disabled={busy || !picked.length}
              onClick={() =>
                release(
                  picked.map(({ row }) => row),
                  renews,
                )
              }
            >
              {picked.length
                ? `${renews ? "重新放行" : "放行"}这 ${picked.length} 条`
                : "先勾上要放行的"}
            </button>
          </div>
        </>
      )}
      {alone.length > 0 && (
        <>
          <h4>这些要一条一条放行</h4>
          <ul className="rows release-many">
            {alone.map((row) => (
              <li key={placeOf(row)}>
                {about(row)}
                {program(row)}
                {can("secret.grant") === "ready" && !programs.barred(row) && (
                  <span className="actions">
                    {row.ids.map((id) => (
                      <button
                        key={id}
                        type="button"
                        disabled={busy || !programs.ready(row)}
                        onClick={() => {
                          const { target, entry, program } = row;
                          one({ id, target, entry, with: row.with, program });
                        }}
                      >
                        {row.ids.length > 1
                          ? `重新放行 ${oneLine(id)}`
                          : "重新放行"}
                      </button>
                    ))}
                  </span>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
    </section>
  );
}
