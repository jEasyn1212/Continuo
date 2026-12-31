/*
 * 存完以后到哪一步了：每一句都从本机服务的回答里来，没做到的不说做到了。只有计算，没有界面。
 */
import { byWaiting } from "../../common";
import type { Preview, Written } from "../../common/entry/types";
import type { Status } from "../../common/sync/model";

/** 一次保存：回答，和保存前看过的影响。 */
export interface Saved {
  written: Written;
  preview?: Preview;
}
export interface Line {
  /**
   * `done` 做完了；`soon` 会自己做完；`you` 要你决定；`not` 没做到，或者先不做；
   * `note` 顺带说一句。
   */
  state: "done" | "soon" | "you" | "not" | "note";
  text: string;
  /** 展开以后的话：是哪几份、为什么、怎么办。 */
  detail?: string;
  /** 去哪里处理。 */
  at?: "todo" | "agents" | "sync";
  /** 待处理里的哪一件。 */
  item?: string;
  /** 排查用的原话。 */
  raw?: string;
}

const list = <T>(items: T[]) => [...new Set(items)];

/**
 * 几次保存合起来说。改给谁用可能要存两份，第二次的回答里已经有第一次留下的，所以等着的只看最后一次。
 */
export function outcomeOf(
  saved: Saved[],
  nameOf: (target: string) => string,
  sync: Pick<
    Status,
    | "head"
    | "unpushed"
    | "remote_configured"
    | "failure"
    | "paused"
    | "conflicts"
  > | null,
  /** 存以前库在哪个版本。重读到新的以前，还不知道推没推上去。 */
  before?: string | null,
  /** 会自己同步。网页不会，App 里看过说明以前也不会。 */
  automatic = true,
): Line[] {
  const kept = saved.filter((s) => s.written.written);
  const last = kept.at(-1);
  if (!last) return [{ state: "done", text: "和存着的一样，没有要改的" }];
  const names = (targets: string[]) => list(targets).map(nameOf).join("、");
  const lines: Line[] = [{ state: "done", text: "存好了" }];

  // 存完那一轮也会说到这台电脑上早就在等的，那些和这次无关。
  const items = new Set(
    kept.flatMap(
      (s) => s.preview?.targets.flatMap((target) => target.items) ?? [],
    ),
  );
  const seen = kept.every((s) => s.preview);
  const keyOf = (key: { target: string; slot: string; id: string }) =>
    `${key.target}:${key.slot}:${key.id}`;
  type Key = Parameters<typeof keyOf>[0];
  const fresh = new Set(
    kept.flatMap(
      (s) =>
        s.written.apply?.held?.filter((h) => h.new).map((h) => keyOf(h.key)) ??
        [],
    ),
  );
  const touchedTargets = new Set(
    kept.flatMap((s) =>
      (s.preview?.targets ?? [])
        .filter((t) => t.items.length)
        .map((t) => t.target),
    ),
  );
  const mine = (key: Key) => !seen || items.has(keyOf(key));
  const own = (row: { key: Key; new?: boolean }) =>
    row.new === undefined
      ? mine(row.key)
      : fresh.has(keyOf(row.key)) &&
        (!seen || touchedTargets.has(row.key.target));

  const wrote = kept.flatMap((s) => s.written.apply?.applied ?? []);
  const { decide, version, parked } = byWaiting(
    last.written.apply?.held,
    last.written.apply?.code_changes,
  );
  const targetsOf = (rows: typeof decide) =>
    list(rows.filter(own).map((h) => h.key.target));
  const held = targetsOf(decide);
  // 一次存几条时，一份配置可能写进了一条、另一条还在等：算在等的里面。
  const applied = list(wrote.filter(mine).map((a) => a.target)).filter(
    (target) => !held.includes(target),
  );
  const stopped = targetsOf(version.filter((h) => !h.tied));
  const barred = targetsOf(parked.filter((h) => !h.tied));
  const tied = targetsOf([...version, ...parked].filter((h) => h.tied));
  const unreachable = kept.flatMap((s) => s.written.apply?.unreachable ?? []);
  const abandoned = list(
    kept.flatMap((s) =>
      (s.preview?.targets ?? [])
        .filter((t) => t.reasons.some((r) => r.reason === "abandoned"))
        .filter((t) => unreachable.some((u) => u.target === t.target))
        .map((t) => t.target),
    ),
  );
  const error = last.written.apply?.error;

  if (applied.length)
    lines.push({
      state: "done",
      text: `写进了 ${applied.length} 份配置`,
      detail: `${names(applied)}。开着的对话要重开才会读到。`,
    });
  if (held.length) {
    const first =
      decide.find((row) => own(row) && mine(row.key)) ?? decide.find(own)!;
    lines.push({
      state: "you",
      text: `${held.length} 份等你决定`,
      detail: `${names(held)}。你决定之前还用旧的。`,
      at: "todo",
      item: keyOf(first.key),
    });
  }
  if (stopped.length)
    lines.push({
      state: "not",
      text: `${stopped.length} 份先不写`,
      detail: `${names(stopped)}。因为 agent 的版本，不用你决定，怎么办在 Agent 里看。`,
      at: "agents",
    });
  if (barred.length)
    lines.push({
      state: "not",
      text: `${barred.length} 份先不写`,
      detail: `${names(barred)}。有个位置现在读写不了，不用你决定，是哪里、怎么办在 Agent 里看。`,
      at: "agents",
    });
  if (tied.length)
    lines.push({
      state: "not",
      text: `${tied.length} 份跟着等`,
      detail: `${names(tied)}。用同一份代码的只能一起换。`,
      at: "agents",
    });
  if (abandoned.length)
    lines.push({
      state: "not",
      text: `${abandoned.length} 份不写`,
      detail: `${names(abandoned)}。之前选了不再管它，要重新交给 Continuo 才会接着写。`,
      at: "agents",
    });
  if (error)
    lines.push({
      state: "not",
      text: "还没写进 agent",
      detail: "存好了，但写进去那一步没做完，下次同步会再试。",
      at: "agents",
      raw: `${error.message} (${error.code})`,
    });
  if (lines.length === 1) lines.push(nothing(kept, last));
  const caughtUp = wrote.filter((a) => !mine(a)).length;
  if (caughtUp)
    lines.push({
      state: "note",
      text: `顺带写进了以前没写的 ${caughtUp} 处`,
    });
  const bundled = decide.filter((row) => !own(row) && row.new);
  if (bundled.length) {
    const entries = list(bundled.map((row) => `${row.key.slot}:${row.key.id}`));
    const allMcp = bundled.every((row) => row.key.slot === "mcp");
    lines.push({
      state: "note",
      text: `另有 ${entries.length} ${allMcp ? "条连接" : "条"}也从库里取代码，会一起决定`,
      at: "todo",
    });
  }
  const earlier = decide.filter((row) => !own(row) && !row.new).length;
  if (earlier)
    lines.push({
      state: "note",
      text: `另有 ${earlier} 处以前的在等你决定`,
      detail: "和这次保存无关。",
      at: "todo",
    });

  if (!sync || (before !== undefined && sync.head === before))
    lines.push({ state: "soon", text: "再推到仓库" });
  else if (!sync.remote_configured)
    lines.push({
      state: "note",
      text: "只存在这台电脑上",
      detail: "还没连私有仓库，别的电脑看不到。",
      at: "sync",
    });
  else if (!sync.unpushed) lines.push({ state: "done", text: "推到仓库了" });
  else if (sync.failure || sync.paused || sync.conflicts.length)
    lines.push({
      state: "not",
      text: "还没推到仓库",
      detail: "同步停着，怎么办在「同步」里看。改动已经存在这台电脑上。",
      at: "sync",
    });
  else if (automatic) lines.push({ state: "soon", text: "半分钟内推到仓库" });
  else
    lines.push({
      state: "not",
      text: "还没推到仓库",
      detail: "这里不会自己同步，别的电脑还看不到这次改动。",
      at: "sync",
    });
  return lines;
}

/** 一份都没写、也没有在等的：为什么。本来该写的，不能只当顺带一说。 */
function nothing(kept: Saved[], last: Saved): Line {
  const unknown = kept.at(-1)?.preview?.unresolved?.length;
  if (unknown)
    return { state: "not", text: `有 ${unknown} 份配置现在算不出，别的不用改` };
  if (last.written.apply?.written_back?.length)
    return { state: "not", text: "旧工具又写了 agent 的文件，先不自动写" };
  if (last.written.apply?.not_started?.length)
    return { state: "not", text: "配置还没写进去过，先在 Agent 里写一次" };
  return { state: "note", text: "没有配置要跟着改" };
}
