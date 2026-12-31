import {
  AWAY,
  byWaiting,
  rightNow,
  GOES_ON,
  oneLine,
  ServiceError,
  type CodeChange,
  type DeclinedHere,
  type HeldEntry,
  type Landing,
  type RegionStatus,
  type Unreached,
} from "..";
import type { MachineStatus, Region } from "./types";

export interface State {
  /** Smaller is more urgent; below 10 something is wrong. */
  rank: number;
  mark: string;
  text: string;
  /** One sentence for the detail: what it means and what to do. */
  about: string;
  /** What is written here is what the library has. */
  same?: boolean;
}
const REGIONS: Record<RegionStatus, State> = {
  conflict: {
    rank: 1,
    mark: "⚠",
    text: "两边都改了",
    about: "同一处内容，库里有新版本，本机文件也被改过。先决定本机那份改动。",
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
    text: "先用旧的",
    about: "有改动在等你决定。决定之前，这里保持上次同意的样子。",
  },
  remove: {
    rank: 11,
    mark: "−",
    text: "会移除",
    about: "库里已经没有这处内容，本机还有。写入或决定以后，才会移除。",
  },
  kept: {
    rank: 19,
    mark: "–",
    text: "文件夹留着",
    about:
      "库里已经没有这个技能，但它的文件夹里有你自己放的或改过的文件，所以整个文件夹都留着。",
  },
  update: {
    rank: 12,
    mark: "↓",
    text: "有更新没写进去",
    about: "库里有新内容，还没写到这个 agent。",
  },
  converged: {
    rank: 20,
    mark: "✔",
    text: "已写入",
    about: "本机文件和库里一样。",
    same: true,
  },
  clean: {
    rank: 20,
    mark: "✔",
    text: "已写入",
    about: "本机文件和库里一样。",
    same: true,
  },
};
/** An entry of the landing waits, and the person is who it waits for. */
const DECIDE: State = {
  ...REGIONS.pending_review,
  mark: "●",
  text: "等你决定",
};
/**
 * Everything that waits does so for the agent, whose version was not right at the last round. It
 * is by now, or the landing would be among the stopped ones.
 */
const HELD_BACK: State = {
  ...REGIONS.pending_review,
  mark: "↓",
  text: "还差同步",
  about:
    "上次同步时没有对上 agent 的版本，现在可以用了。再同步一次之前，这里保持上次同意的样子。",
};
/** Only the list on the sync page says what for, and it was not read. */
const HELD: State = {
  ...REGIONS.pending_review,
  about: "有改动还没有写进来，这里保持上次同意的样子。",
};
/** The landing is fine, but another one that runs the same copy of the code stands still. */
const TIED: State = {
  ...REGIONS.pending_review,
  about: "有一处代码要和别的配置一起换，那边现在停着，所以这里先用旧的。",
};
/** The same, and that other one only waits for the next round. */
const TIED_BACK: State = {
  ...HELD_BACK,
  about:
    "有一处代码要和别的配置一起换，那边的 agent 版本已经可以用了，只差再同步一次。在那之前，这里先用旧的。",
};
/** What was undone here goes on as it was, until the person has it follow the library again. */
const STAYS: State = {
  rank: 18,
  mark: "–",
  text: "停在你选的版本",
  about:
    "这里有改动你撤回过，或者选了不要，所以保持原来的样子。想反悔，到「同步」的记录里点「重新跟着更新」。",
};
/** `kept` for one key of a file, where a folder has no locator. */
const BY_HAND: State = {
  rank: 12,
  mark: "✎",
  text: "有一项要手工删",
  about:
    "库里已经没有这一项，但它在配置文件里的写法没法只删它自己，所以 Continuo 没有动。要删就自己改那个文件，再按 ⌘R 重新读一遍。",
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
  text: "还没写进去",
  about: "还没有写进这个 agent，写进去或者交接以后才会自动更新。",
};
const DISABLED: State = {
  rank: 21,
  mark: "–",
  text: "这台电脑停用了",
  about: "这台电脑选择了不写它。",
};
const PAUSED: State = {
  rank: 0,
  mark: "⚠",
  text: "旧工具又写了，先停着",
  about:
    "旧工具又写了这里的文件，Continuo 先不自动写，免得和它来回覆盖。停掉旧工具，删掉它写的内容，再同步一次就继续；是哪个工具、怎么停，写在「待处理」里。",
};
const GIVEN_BACK: State = {
  rank: 8,
  mark: "–",
  text: "已还原",
  about:
    "你把它还原到了交接之前，所以 Continuo 先不自动写它，库照常同步。要恢复，就重新写入，或者再交接一次。",
};
const LOST: State = {
  rank: 1,
  mark: "⚠",
  text: "交接记录不见了",
  about:
    "分不清这份配置你有没有还原过，所以先不写它。到设置的「交接和还原」里处理。",
};
const ABSENT: State = {
  rank: 5,
  mark: "⚠",
  text: "本机没找到",
  about:
    "要写的文件夹里没有这个 agent 的配置。先在这台电脑上装好并运行一次，再按 ⌘R 重新读一遍。",
};
/** Everything else of the landing goes on. */
const SKIPPED: State = {
  rank: 12,
  mark: "⚠",
  text: "有内容读不了",
  about:
    "库里有内容的开头写坏了，读不了，所以只有它没更新，其他内容照常。到「提示词」或「技能」里改好就行。",
};
/** Everything else of the landing goes on. */
const OWN: State = {
  rank: 12,
  mark: "–",
  text: "有内容归 agent 自己管",
  about:
    "库里有内容要放的位置上，已经有 agent 自己的一份，所以没有动它。其他内容照常。",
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
  about: "没能读出这份配置现在的状态。",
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
  list?: {
    held: HeldEntry[];
    code_changes?: CodeChange[];
    stopped?: { target: string }[];
  },
  declined?: DeclinedHere[],
  unreached?: Unreached[],
): State {
  const { status: ready, id } = landing;
  if (ready.state === "disabled") return DISABLED;
  if (ready.state === "pending")
    return {
      rank: 4,
      mark: "⚠",
      text: `要先设置 ${ready.missing.join("、")}`,
      about: "这一套里有几个文件夹每台电脑要自己填，填好之前不会写入。",
    };
  if (ready.state === "blocked") return REGIONS.blocked;
  if (!status) return otherwise;
  if (status.interrupted && !status.targets.length) return UNREAD;
  if (status.takeover?.paused_targets?.includes(id)) return PAUSED;
  // A round tried to write it, so the next one does too.
  const barred = unreached?.find((l) => l.target === id);
  const unavailable = status.unavailable.find((u) => u.target === id);
  if (unavailable) {
    const { code, details } = unavailable.error;
    // Without a place the reason is a code, not a sentence.
    if (details?.path && details.reason)
      return {
        ...UNREADABLE,
        text: "停着，没有写",
        about: `${oneLine(`${details.path}：${details.reason}`)}。${barred ? GOES_ON : ""}`,
      };
    if (details?.missing_directory)
      return {
        ...ABSENT,
        text: "文件夹不在",
        about: `文件夹 ${oneLine(details.missing_directory)} 现在不在，所以没有写这里。${AWAY}${barred ? GOES_ON : "再按 ⌘R 重新读一遍。"}`,
      };
    return code === "not_found" ? ABSENT : UNREADABLE;
  }
  if (status.takeover?.lost) return LOST;
  const abandoned = status.targets.find((t) => t.target === id)?.abandoned;
  if (abandoned)
    return { rank: 4, mark: "⚠", text: "要重新交接", about: abandoned };
  if (barred)
    return {
      ...UNREADABLE,
      text: "停着，没有写",
      about: `上次同步没有更新这里${barred.shared ? "：有一份和它用同一个位置的停着，所以一起停" : ""}。${oneLine(`${barred.path}：${barred.reason}`)}。${GOES_ON}`,
    };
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
  const [old] = declinedAt(declined, id);
  if (held.some((item) => waiting.includes(item))) {
    const { decide, version, parked } = byWaiting(
      list?.held,
      list?.code_changes,
    );
    const here = (e: HeldEntry) => held.includes(e.item);
    const tied = [...version, ...parked].filter((e) => here(e) && e.tied);
    states.unshift(
      decide.some(here)
        ? DECIDE
        : version.some((e) => here(e) && !e.tied)
          ? HELD_BACK
          : !tied.length
            ? HELD
            : tied.every(
                  ({ tied: lead }) =>
                    !lead!.unreachable && rightNow(lead!.item, list?.stopped),
                )
              ? TIED_BACK
              : TIED,
    );
  } else if (held.length && !old) states.push(STAYS);
  // It has what was approved here, which is not what the library has.
  if (old)
    states.push({
      rank: 18,
      mark: "–",
      text: "用旧代码",
      about: "除了下面这处代码，别的内容和库里一样。",
    });
  if (unreadableOf(status, id).length) states.push(SKIPPED);
  if (ownOf(status, id).length) states.push(OWN);
  // Written once, and the library has nothing for it now.
  if (!states.length) return REGIONS.clean;
  return states.reduce((worst, s) => (s.rank < worst.rank ? s : worst));
}

export const declinedAt = (
  declined: DeclinedHere[] | undefined,
  target: string,
) =>
  declined?.filter((change) =>
    change.items.some(({ item }) => item.startsWith(`${target}:`)),
  ) ?? [];

/** Why nothing is written for the agent of this landing now. */
export const stoppedOf = (status: MachineStatus | undefined, target: string) =>
  status?.targets.find((t) => t.target === target)?.stopped;

export const regionsOf = (
  status: MachineStatus | undefined,
  target: string,
): Region[] => status?.targets.find((t) => t.target === target)?.regions ?? [];

/** The person gave this landing back and did not have it written since. */
/** `local.status` refuses to list the landings while a write is open, and names that write. */
export function stoppedWrite(error: unknown): MachineStatus | undefined {
  if (!(error instanceof ServiceError)) return;
  const write = error.details.interrupted as MachineStatus["interrupted"];
  return write && { targets: [], unavailable: [], interrupted: write };
}

/** What has to be finished before anything else can be previewed or written, and where. */
export const unfinished = (status?: MachineStatus) =>
  status?.interrupted
    ? "上次写到一半停了。先到「待处理」里把它收好，再处理这里。"
    : status?.takeover?.revert_incomplete
      ? "上次还原没有做完。先到「待处理」里做完，再处理这里。"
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
  return !!status && !status.interrupted && (!row || !!row.not_started);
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
 * Entries of a landing (`target:slot:id`) that stay as approved: those that wait, which is
 * `waiting` of `sync.status`, and those that were turned down or undone here. An entry that cannot
 * be read waits for a correction instead, and keeps nothing else waiting.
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
