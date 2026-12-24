import { oneLine, type Landing, type RegionStatus } from "../common";
import type { MachineStatus, Region } from "./types";

export interface State {
  /** Smaller is more urgent; below 10 something is wrong. */
  rank: number;
  mark: string;
  text: string;
  /** One sentence for the detail: what it means and what to do. */
  about: string;
}
const REGIONS: Record<RegionStatus, State> = {
  conflict: {
    rank: 1,
    mark: "⚠",
    text: "两边都改了",
    about:
      "同一处内容，知识库里有新版本，本机文件也被改过。先决定本机那份改动。",
  },
  blocked: {
    rank: 2,
    mark: "⚠",
    text: "被挡住",
    about: "Continuo 认不出这处内容现在的样子，所以不会写它。",
  },
  deleted: {
    rank: 3,
    mark: "⚠",
    text: "内容不见了",
    about: "Continuo 写过的内容在本机不见了。可以恢复，也可以不再管理。",
  },
  edited: {
    rank: 10,
    mark: "✎",
    text: "本机改过",
    about: "写入以后，有人或别的程序改了这里。先决定这份改动，再继续写入。",
  },
  pending_review: {
    rank: 11,
    mark: "❄",
    text: "冻结中",
    about: "有改动在等你决定。决定之前，这里保持上次批准的样子。",
  },
  remove: {
    rank: 11,
    mark: "−",
    text: "会移除",
    about: "知识库里已经没有这处内容，本机还有。写入或决定以后，才会移除。",
  },
  kept: {
    rank: 19,
    mark: "–",
    text: "文件夹留着",
    about:
      "知识库里已经没有这个技能，但它的文件夹里有你自己放的或改过的文件，所以整个文件夹都留着。",
  },
  update: {
    rank: 12,
    mark: "↓",
    text: "有更新没写入",
    about: "知识库里有新内容，还没写到这个 agent。",
  },
  converged: {
    rank: 20,
    mark: "✔",
    text: "一致",
    about: "本机文件和知识库一样。",
  },
  clean: {
    rank: 20,
    mark: "✔",
    text: "一致",
    about: "本机文件和知识库一样。",
  },
};
/** `kept` for one key of a file, where a folder has no locator. */
const BY_HAND: State = {
  rank: 12,
  mark: "✎",
  text: "有一项要手工删",
  about:
    "知识库里已经没有这一项，但它在配置文件里的写法没法只删它自己，所以 Continuo 没有动。要删就自己改那个文件，再点「刷新」。",
};
/** A state this page does not know yet, from a newer service. */
const UNKNOWN: State = {
  rank: 9,
  mark: "?",
  text: "状态看不懂",
  about: "本机服务给出了这个页面还不认识的状态。更新 Continuo 后再看。",
};
const NEVER: State = {
  rank: 13,
  mark: "○",
  text: "还没写入",
  about: "还没有写进这个 agent，应用或接管以后才会自动更新。",
};
const DISABLED: State = {
  rank: 21,
  mark: "–",
  text: "本机已停用",
  about: "这台电脑选择了不写它。",
};
const PAUSED: State = {
  rank: 0,
  mark: "⚠",
  text: "旧工具写回，已暂停",
  about: "旧工具又改了这里的文件，Continuo 先停下，不和它来回覆盖。",
};
const GIVEN_BACK: State = {
  rank: 8,
  mark: "–",
  text: "已退回接管",
  about:
    "你退回了这里的接管，所以 Continuo 先不自动写它，知识库照常同步。要恢复，可以重新应用，或者重新接管。",
};
const LOST: State = {
  rank: 1,
  mark: "⚠",
  text: "接管记录不见了",
  about: "分不清这个落点你有没有退回过，所以先不写它。在下面的「接管」里处理。",
};
const ABSENT: State = {
  rank: 5,
  mark: "⚠",
  text: "本机没找到",
  about:
    "布局写的目录里没有这个 agent 的配置。先在这台电脑上装好并运行一次，再点「刷新」。",
};
/** Everything else of the landing goes on. */
const SKIPPED: State = {
  rank: 12,
  mark: "⚠",
  text: "有内容读不了",
  about:
    "知识库里有内容的开头写坏了，读不了，所以只有它没更新，其他内容照常。到知识库里改好就行。",
};
/** Everything else of the landing goes on. */
const OWN: State = {
  rank: 12,
  mark: "–",
  text: "有内容归 agent 自己管",
  about:
    "知识库里有内容要放的位置上，已经有 agent 自己的一份，所以没有动它。其他内容照常。",
};
/** What is wrong and what to do stands below it, in the words of the service. */
const STOPPED: State = {
  rank: 2,
  mark: "⚠",
  text: "因为版本，先不写",
  about: "",
};
/** The answer comes by itself; the words of the service stand below it. */
const ASKING: State = {
  rank: 14,
  mark: "…",
  text: "正在问版本",
  about: "",
};
export const UNREADABLE: State = {
  rank: 2,
  mark: "⚠",
  text: "读不出来",
  about: "没能读出这个落点现在的状态。",
};
export const READING: State = {
  rank: 14,
  mark: "…",
  text: "读取中",
  about: "",
};
export const UNREAD: State = {
  rank: 14,
  mark: "–",
  text: "没有读取",
  about: "",
};

/** The worst state among a landing's managed places. */
export function stateOf(
  landing: Landing,
  status: MachineStatus | undefined,
  otherwise: State,
  waiting: string[] = [],
): State {
  const { status: ready, id } = landing;
  if (ready.state === "disabled") return DISABLED;
  if (ready.state === "pending")
    return {
      rank: 4,
      mark: "⚠",
      text: `要先设置 ${ready.missing.join("、")}`,
      about:
        "布局用到了要在每台电脑上单独填的值。请在下面的「布局变量」里填好，填好之前不会写入。",
    };
  if (ready.state === "blocked") return REGIONS.blocked;
  if (!status) return otherwise;
  if (status.takeover?.paused_targets?.includes(id)) return PAUSED;
  const unavailable = status.unavailable.find((u) => u.target === id);
  if (unavailable) {
    const { code, details } = unavailable.error;
    // Without a place the reason is a code, not a sentence.
    if (details?.path && details.reason)
      return {
        ...UNREADABLE,
        text: "停着，没有写",
        about: oneLine(`${details.path}：${details.reason}`),
      };
    return code === "not_found" ? ABSENT : UNREADABLE;
  }
  if (status.takeover?.lost) return LOST;
  if (givenBack(status, id)) return GIVEN_BACK;
  if (notStarted(status, id)) return NEVER;
  const stopped = stoppedOf(status, id);
  if (stopped) return stopped.reason === "asking" ? ASKING : STOPPED;
  const regions = regionsOf(status, id);
  const held = heldOf(status, id, waiting);
  const states = regions
    .filter((r) => !held.length || !undecided(r))
    .map((r): State =>
      r.status === "kept" && r.region.locator?.startsWith("/")
        ? BY_HAND
        : (REGIONS[r.status] ?? UNKNOWN),
    );
  if (held.length) states.push(REGIONS.pending_review);
  if (unreadableOf(status, id).length) states.push(SKIPPED);
  if (ownOf(status, id).length) states.push(OWN);
  // Written once, and the library has nothing for it now.
  if (!states.length) return REGIONS.clean;
  return states.reduce((worst, s) => (s.rank < worst.rank ? s : worst));
}

/** Why nothing is written for the agent of this landing now. */
export const stoppedOf = (status: MachineStatus | undefined, target: string) =>
  status?.targets.find((t) => t.target === target)?.stopped;

export const regionsOf = (
  status: MachineStatus | undefined,
  target: string,
): Region[] => status?.targets.find((t) => t.target === target)?.regions ?? [];

/** The person gave this landing back and did not have it written since. */
/** What has to be finished before anything else can be previewed or written, and where. */
export const unfinished = (status?: MachineStatus) =>
  status?.interrupted
    ? "上次的写入中断了。先在最上面把它处理好，再处理这里。"
    : status?.takeover?.revert_incomplete
      ? "上次整批退回没有做完。先在下面的「接管」里做完，再处理这里。"
      : null;

export const givenBack = (
  status: MachineStatus | undefined,
  target: string,
): boolean =>
  !!status?.takeover?.given_back?.some((row) => row.target === target) ||
  !!status?.targets.find((t) => t.target === target)?.given_back;

/** Nobody applied this landing or took it over here yet: no round writes it. */
export const notStarted = (
  status: MachineStatus | undefined,
  target: string,
): boolean => {
  const row = status?.targets.find((t) => t.target === target);
  return !!status && (!row || !!row.not_started);
};

export const unreadableOf = (
  status: MachineStatus | undefined,
  target: string,
) => status?.targets.find((t) => t.target === target)?.unreadable ?? [];

/** Places left to the agent. Those that wait for an answer are among what waits. */
export const ownOf = (status: MachineStatus | undefined, target: string) =>
  (status?.targets.find((t) => t.target === target)?.own ?? []).filter(
    (place) => place.state !== "waiting",
  );

/**
 * Entries of a landing that wait for a decision (`target:slot:id`); `waiting` is `sync.status`.
 * An entry that cannot be read waits for a correction instead, and keeps nothing else waiting.
 */
export const heldOf = (
  status: MachineStatus | undefined,
  target: string,
  waiting: string[] = [],
): string[] =>
  [...new Set([...(status?.held_back?.items ?? []), ...waiting])].filter(
    (i) =>
      i.startsWith(`${target}:`) &&
      !unreadableOf(status, target).some(({ kind = "skill", id }) =>
        (kind === "note" ? ["always", "on_demand"] : [kind]).some(
          (slot) => i === `${target}:${slot}:${id}`,
        ),
      ),
  );

/** Not readable where the layout points now: the landing moved, and that waits for a decision. */
const undecided = (r: Region) => r.status === "blocked" && !r.actions.length;

/** Places that need a person before anything is written: changed by hand, deleted or unclear. */
export const editsOf = (regions: Region[], held: string[]) =>
  regions.filter(
    (r) =>
      ["edited", "conflict", "deleted", "blocked"].includes(r.status) &&
      !(held.length && undecided(r)),
  );
