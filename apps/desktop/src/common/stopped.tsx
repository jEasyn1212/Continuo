import { decisions, type CodeChange } from "./decisions";
import { useShell } from "./shell";
import { visible } from "./visible";

/**
 * Why nothing is written for an agent now although nothing is wrong with the library: its
 * version is not known, not supported, or it did not say it this time. The words are the ones
 * of the takeover preview.
 */
export interface Stopped {
  agent: string;
  /** `asking`: nothing is wrong, the answer is still to come. */
  reason: "asking" | "no_answer" | "version_unknown" | "version_unsupported";
  /** What is wrong, without a full stop. */
  what: string;
  /** What to do, in whole sentences. */
  next: string;
}
const REASONS = ["no_answer", "version_unknown", "version_unsupported"];

export interface Waits {
  /** `target:slot:id`. */
  item: string;
  reasons?: { reason: string }[];
  /** It stands still because of a place on this machine. */
  unreachable?: object;
}
/** Whether an entry waits for its agent, not for a decision. */
export const waitsForAgent = ({ reasons }: Pick<Waits, "reasons">) =>
  !!reasons?.some((r) => REASONS.includes(r.reason));
/** It does, and once the version is known somebody is asked all the same. */
export const asksAfterwards = (entry: Pick<Waits, "reasons">) =>
  waitsForAgent(entry) &&
  entry.reasons!.some((r) => !REASONS.includes(r.reason));

/** `tied`: the entry that stands still, and this one can only be accepted together with it. */
export type Sorted<T> = T & { tied?: T };
/**
 * Entries somebody can decide now, those that wait for the version of their agent, and those
 * that stand still because of a place on this machine. What runs the same copy of the code as
 * one that cannot be accepted cannot be either: it goes where that one is. Sort all entries,
 * then pick: the one that stands still may be of another landing.
 */
export function byWaiting<T extends Waits>(
  entries: T[] = [],
  changes?: CodeChange[] | null,
) {
  const leads = new Map<string, T>();
  for (const group of changes?.flatMap((c) => c.together) ?? []) {
    const rows = entries.filter((e) => group.includes(e.item));
    const lead = rows.find((e) => e.unreachable) ?? rows.find(waitsForAgent);
    if (lead) for (const item of group) leads.set(item, lead);
  }
  const rows = entries.map((e): Sorted<T> => {
    const tied = leads.get(e.item);
    return !tied || e.unreachable || waitsForAgent(e) ? e : { ...e, tied };
  });
  const why = (e: Sorted<T>) => e.tied ?? e;
  const parked = rows.filter((e) => why(e).unreachable);
  const rest = rows.filter((e) => !why(e).unreachable);
  return {
    decide: rest.filter((e) => !waitsForAgent(why(e))),
    version: rest.filter((e) => waitsForAgent(why(e))),
    parked,
  };
}
export interface Counts {
  /** How many times somebody has to decide, and about how many entries. */
  times: number;
  decide: number;
  version: number;
  parked: number;
}
/** The one way to count them, wherever a number is said. */
export function countsOf(
  entries: Waits[],
  changes?: CodeChange[] | null,
): Counts {
  const { decide, version, parked } = byWaiting(entries, changes);
  return {
    times: decisions(decide, changes),
    decide: decide.length,
    version: version.length,
    parked: parked.length,
  };
}

/**
 * Whether the version of the agent an entry waited for is right by now, and only a round is
 * missing. `stopped`: the landings whose agent is still not right, as `sync.held` lists them.
 */
export const rightNow = (item: string, stopped?: { target: string }[]) =>
  !!stopped && !stopped.some(({ target }) => target === item.split(":")[0]);
/** What becomes of an entry that waits for its agent: the same words on every page. */
export const agentText = (entry: Pick<Waits, "reasons">, right = false) =>
  `先停着，现在不用你决定。${right ? "版本已经可以用了，" : "版本对了"}再同步一次，${asksAfterwards(entry) ? "之后会先问你" : "就会自动写入"}。`;
export function SyncAgain() {
  const { openPage } = useShell();
  return (
    <button type="button" onClick={() => openPage("sync", "overview")}>
      去再同步一次
    </button>
  );
}

/**
 * The one way to show it. Several landings of an agent are one thing to do. `byHand`: no round
 * writes this landing, with or without a version.
 */
export function AgentStops({
  items,
  byHand,
}: {
  items?: Stopped[];
  byHand?: boolean;
}) {
  const each = new Map(items?.map((s) => [`${s.what}\0${s.next}`, s]));
  return [...each].map(([key, { reason, what, next }]) =>
    reason === "asking" ? (
      <p key={key} role="status" className="muted">
        {visible(what)}…{visible(next)}
      </p>
    ) : (
      <div key={key} className="notice warn">
        <strong>{visible(what)}，所以先不写它</strong>
        <p>
          {visible(next)}
          内容没有问题，不用在这里决定什么。
          {byHand
            ? "改好以后也不会自动写，要你自己应用或者接管。"
            : "改好以后再同步一次，能自动写入的就会接着写，带命令或引用这类的会先问你。"}
        </p>
      </div>
    ),
  );
}
