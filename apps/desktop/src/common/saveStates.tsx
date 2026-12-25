import {
  standStill,
  type DeclinedHere,
  type HeldEntry,
  type Unreached,
} from "./held";
import type { Stopped } from "./stopped";
import type { Unread } from "./unread";

/** `sync.status`. Times are seconds since 1970. */
export interface SyncStatus {
  head: string;
  checkout: string | null;
  applied: string | null;
  remote: string | null;
  unpushed: number;
  oldest: number | null;
  fetched_at: number | null;
  external_changes: number;
  held: string[];
  pins: string[];
  /** Changes of code this machine goes without; nobody is asked about them. */
  declined?: DeclinedHere[];
  conflicts: string[];
  notices: { record: string; at: number; entries: string[] }[];
  summary: { offline: number; entries: string[]; at: number } | null;
  paused: string | null;
  /** `error`: it failed so often that only the person has it tried again. */
  failure: {
    count: number;
    error?: {
      code: string;
      message: string;
      details?: Record<string, unknown>;
    } | null;
  } | null;
  /**
   * What the last round could not write. With `landings` it is only these, and everything else
   * is fine; without, the whole round stopped.
   */
  last_error?: {
    /** Since when it is like this. */
    at: number;
    code: string;
    message: string;
    details?: Record<string, unknown> | null;
    landings: Unreached[];
  } | null;
  remote_configured?: boolean;
  /** What is applied without asking, until the person has acknowledged it once. */
  disclosure?: string[] | null;
}
/** Why no sync writes a landing, by the reason a preview gives: the person starts it. */
export const BY_HAND: Record<string, string> = {
  given_back: "你退回了它的接管，重新应用或重新接管以后才写",
  not_started: "还没有写进这个 agent，应用或接管以后才会自动更新",
  takeover_lost: "这台电脑的接管记录不见了，先不写任何落点",
  written_back: "旧工具又写了它的文件，停掉旧工具、删掉它写的内容以后才写",
};
export type RegionStatus =
  | "clean"
  | "update"
  | "edited"
  | "conflict"
  | "converged"
  | "deleted"
  /** Gone from the library and still on this machine, until written or decided. */
  | "remove"
  /** Gone from the library too, but its folder has files that are not Continuo's to remove. */
  | "kept"
  | "pending_review"
  | "blocked";
/** `local.status`: the managed fragments of each landing. Digests only, never contents. */
export interface OwnPlace {
  path: string;
  /** The key or the marked part inside the file; without it the whole file or folder. */
  locator?: string;
  /** The entries that would go there. */
  items: string[];
  /** The person gave it back to the agent. */
  returned: boolean;
  /** Something there has to change first; `why` says what. */
  stuck?: boolean;
  /** `declined`: the person chose the agent's; `found`: no round looked at it since. */
  state: "waiting" | "declined" | "found";
  /** One sentence, ready to be shown. */
  why: string;
  next: string;
}
export interface LocalStatus {
  targets: {
    /** What a person has to change in a file first, ready to be shown. */
    manual_steps?: string[];
    target: string;
    agent: string;
    regions: {
      region: { target: string; path: string; locator: string | null };
      status: RegionStatus;
      actions: ("reclaim" | "restore" | "unmanage")[];
      other_targets: string[];
    }[];
    /** Its takeover was given back: only the person writes there until they apply it. */
    given_back?: { batch_id: string; at: number };
    /** Nobody applied it or took it over on this computer yet, so nothing is written by itself. */
    not_started?: boolean;
    /** Skills and notes whose version in the library cannot be read, so it is not written. */
    unreadable?: Unread[];
    /** Places where the agent has something of its own, which nothing replaces unasked. */
    own?: OwnPlace[];
    /** Nothing is written because of the version of the agent; nothing else is wrong. */
    stopped?: Stopped;
  }[];
  unavailable: {
    target: string;
    error: {
      code: string;
      message: string;
      /** For the person, when the service has it: what is in the way, and why. */
      details?: { path?: string; reason?: string } | null;
    };
  }[];
  held_back?: { items: string[] };
  /** Files with encrypted content that other accounts can read; the next write tightens them. */
  readable_by_others?: { paths: string[] };
  /** A write that stopped halfway. One of a takeover that needs the person is in `takeover`. */
  interrupted?: { method: string; changed: number };
  /** Only on a machine where a takeover was made or tried. */
  takeover?: TakeoverStatus;
}
/** Times are seconds since 1970. */
export interface TakeoverStatus {
  /** Marks of an earlier tool that are there now, one per file and mark. */
  alerts: {
    batch_id: string;
    path: string;
    targets: string[];
    marker: string;
    /** Which one wrote it, and how to stop that. */
    tool?: string;
    stop?: string;
    observed_digest: string | null;
    detected_at: number;
  }[];
  /** Landings nothing writes by itself while such a mark is in a file of theirs. */
  paused_targets: string[];
  /** The batch Continuo manages now. */
  active: {
    batch_id: string;
    layout: string;
    targets: string[];
    created_at: number;
    backup_path: string;
  } | null;
  /** Landings of batches that were given back and not written since. */
  given_back?: { target: string; batch_id: string; at: number }[];
  /** The record is gone, and with it which landings were given back: none is written. */
  lost?: boolean;
  /** Links into a copy a revert made, whose content somebody edited: no library has that. */
  edited_copies?: EditedCopy[];
  /** 退回未完成: retry with `local.takeover_revert` for the same batch. */
  revert_incomplete: {
    batch_id: string;
    reason: string;
    paths: string[];
    recorded_at: number;
  } | null;
}

export interface EditedCopy {
  link: string;
  copy: string;
  files: string[];
  choice?: "edited" | "original";
}

export interface SaveState {
  /** `done` is only for what was read back; `unknown` when nobody can tell. */
  tone: "done" | "todo" | "warn" | "unknown";
  text: string;
}
export interface SaveStateSet {
  /** 已存到本机 */
  saved: SaveState;
  /** 已推到 Git */
  pushed: SaveState;
  /** 原生文件已写 */
  written: SaveState;
  /** 需在 agent 中重新加载 */
  reload: SaveState;
}

/**
 * The four states, each from its own source and never one from another. Without `local`
 * (`local.status` needs more permission) the native files are judged by what the last sync
 * round applied. `held`: what waits, for the landings that share a place nobody can read.
 */
export function saveStates(
  sync: SyncStatus,
  local?: LocalStatus,
  held?: HeldEntry[],
): SaveStateSet {
  const written = native(sync, local, held);
  return {
    saved: sync.external_changes
      ? {
          tone: "warn",
          text: `库文件夹里有 ${sync.external_changes} 处改动还没存进库`,
        }
      : { tone: "done", text: "已存到本机" },
    pushed: !sync.unpushed
      ? { tone: "done", text: "已推到 Git" }
      : {
          tone: "todo",
          text: sync.remote
            ? `还有 ${sync.unpushed} 次提交没推`
            : `还没推送过，本机有 ${sync.unpushed} 次提交`,
        },
    written,
    reload:
      written.tone === "unknown"
        ? { tone: "unknown", text: "还没有写入，不用重新加载" }
        : {
            tone: "unknown",
            text: "看不到 agent 是否已加载。写入后请在 agent 里开新会话",
          },
  };
}

function native(
  sync: SyncStatus,
  local?: LocalStatus,
  held?: HeldEntry[],
): SaveState {
  if (!local) {
    if (!sync.applied) return { tone: "unknown", text: "还没有写入记录" };
    return sync.applied === sync.head && !sync.held.length
      ? { tone: "done", text: "原生文件已写" }
      : { tone: "todo", text: "库里有更新还没写入" };
  }
  if (local.takeover?.lost)
    return { tone: "warn", text: "接管记录不见了，先不写任何落点" };
  const again = local.takeover?.paused_targets?.length;
  if (again)
    return {
      tone: "warn",
      text: `旧工具又写了 ${again} 个落点的文件，先不写它们`,
    };
  // What only the person writes, given back or never applied, is not waiting for anything.
  const targets = local.targets.filter((t) => !t.given_back && !t.not_started);
  if (local.targets.length && !targets.length)
    return {
      tone: "unknown",
      text: local.targets.some((t) => t.given_back)
        ? "你退回了接管，先不自动写"
        : "还没有写进 agent，应用或接管以后才会自动更新",
    };
  const barred = standStill(sync.last_error?.landings, held);
  if (barred.size && local.unavailable.every((u) => barred.has(u.target)))
    return {
      tone: "warn",
      text: `有${held ? ` ${barred.size} 个` : ""}落点停着，没有写`,
    };
  const stopped = targets.filter((t) => t.stopped);
  const regions = targets
    .filter((t) => !t.stopped)
    .flatMap((t) => t.regions.map((r) => r.status));
  const count = (...wanted: RegionStatus[]) =>
    regions.filter((status) => wanted.includes(status)).length;
  const trouble =
    count("edited", "conflict", "deleted", "blocked") +
    local.unavailable.length;
  if (trouble) return { tone: "warn", text: `有 ${trouble} 处要先处理` };
  const asking = stopped.filter((t) => t.stopped!.reason === "asking").length;
  if (stopped.length > asking)
    return {
      tone: "warn",
      text: `有 ${stopped.length - asking} 个 agent 因为版本的原因先不写`,
    };
  if (asking)
    return { tone: "unknown", text: `正在问 ${asking} 个 agent 的版本` };
  const known = count(
    "clean",
    "converged",
    "update",
    "pending_review",
    "remove",
    "kept",
  );
  if (known < regions.length)
    return {
      tone: "unknown",
      text: `有 ${regions.length - known} 处的状态看不懂，更新 Continuo 后再看`,
    };
  const removing = count("remove");
  const waiting =
    count("update", "pending_review") || (removing ? 0 : sync.held.length);
  if (waiting || removing)
    return {
      tone: "todo",
      text: `有 ${[
        waiting && `${waiting} 处更新`,
        removing && `${removing} 处移除`,
      ]
        .filter(Boolean)
        .join("、")}还没写入`,
    };
  const never = targets.filter((t) => !t.regions.length).length;
  if (never === targets.length)
    return { tone: "unknown", text: "还没有写入过" };
  if (never) return { tone: "todo", text: `还有 ${never} 个落点没写入` };
  return { tone: "done", text: "原生文件已写" };
}

const ROWS: [keyof SaveStateSet, string][] = [
  ["saved", "本机知识库"],
  ["pushed", "Git 私有仓"],
  ["written", "agent 的原生文件"],
  ["reload", "agent 里重新加载"],
];
const MARKS = { done: "✓", todo: "↓", warn: "!", unknown: "–" };

/** The four states side by side. One being done never stands in for another. */
export function SaveStates({ states }: { states: SaveStateSet }) {
  return (
    <dl className="save-states" aria-label="改动到了哪一步">
      {ROWS.map(([key, name]) => (
        <div key={key} className={`save-${states[key].tone}`}>
          <dt>{name}</dt>
          <dd>
            <span aria-hidden="true">{MARKS[states[key].tone]}</span>
            {states[key].text}
          </dd>
        </div>
      ))}
    </dl>
  );
}
