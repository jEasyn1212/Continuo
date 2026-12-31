/*
 * 别人写的技能有没有新版本。只在人要看时才联网，一次看一个；看过的记着，换页不丢，技能一变就作废。
 * 只拉到隔离的地方比较，不改库。
 */
import { useSyncExternalStore } from "react";
import { call, patient } from "../../common";
import type { Item } from "../../data";
import type { Pin, Update } from "../../common/entry/types";

type Row = Pick<Item, "id" | "version">;
export interface Look {
  /** 看的时候技能是哪个版本。 */
  version: string;
  /** 看的是哪个分支；不写就是一直跟的那个，空的是默认分支。 */
  branch?: string;
  update?: Update;
  error?: unknown;
}
interface State {
  looks: ReadonlyMap<string, Look>;
  /** 正在挨个看：第几个，一共几个。 */
  run: { at: number; all: number } | null;
}
let state: State = { looks: new Map(), run: null };
let stopped = false;
const watching = new Set<() => void>();
function change(next: Partial<State>) {
  state = { ...state, ...next };
  watching.forEach((tell) => tell());
}
export const useUpdates = () =>
  useSyncExternalStore(
    (tell) => {
      watching.add(tell);
      return () => watching.delete(tell);
    },
    () => state,
  );

/** 看过的结果；技能后来变了的不算。 */
export function lookOf({ looks }: State, row: Row): Look | undefined {
  const found = looks.get(row.id);
  return found?.version === row.version ? found : undefined;
}
export const hasNew = (look?: Look) => !!look?.update && !look.update.unchanged;

/** 不写 `id` 是全部忘掉。 */
export function forget(id?: string) {
  const looks = new Map(id ? state.looks : []);
  if (id) looks.delete(id);
  change({ looks });
}
export async function look(row: Row, branch?: string): Promise<Look> {
  const params = { id: row.id, ...(branch !== undefined && { branch }) };
  const answer = await patient(() =>
    call<Update>("vendor.preview_update", params),
  ).then(
    (update) => ({ update }),
    (error: unknown) => ({ error }),
  );
  const found: Look = { version: row.version, branch, ...answer };
  change({ looks: new Map(state.looks).set(row.id, found) });
  return found;
}
/** 挨个看一遍。换页也接着看，`stop` 是看完手上这个就停。 */
export async function lookAll(rows: Row[]) {
  if (state.run) return;
  stopped = false;
  for (const [index, row] of rows.entries()) {
    if (stopped) break;
    change({ run: { at: index + 1, all: rows.length } });
    await look(row);
  }
  change({ run: null });
}
export const stop = () => {
  stopped = true;
};

/** `https://github.com/作者/仓库.git` 说成「作者/仓库」，别的网站带上名字。 */
export const repoName = (repo: string) =>
  repo
    .replace(/^[a-z+]+:\/\/(?:[^/@]*@)?/i, "")
    .replace(/^github\.com\//i, "")
    .replace(/\.git\/?$/, "");
/** 提交号只写前几位。 */
export const short = (commit: string) => commit.slice(0, 7);
/** 一直跟的分支：空的是来源的默认分支，`undefined` 是几份记得不一样。 */
export const recorded = (pins: Pin[]): string | undefined =>
  pins.length && pins.every((p) => p.branch === pins[0].branch)
    ? (pins[0].branch ?? "")
    : undefined;
export const branchText = (branch: string) =>
  branch ? `「${branch}」分支` : "默认分支";
