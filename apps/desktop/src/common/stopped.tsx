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

interface Waits {
  reasons?: { reason: string }[];
}
/** Whether an entry waits for its agent, not for a decision. */
export const waitsForAgent = ({ reasons }: Waits) =>
  !!reasons?.some((r) => REASONS.includes(r.reason));
/** It does, and once the version is known somebody is asked all the same. */
export const asksAfterwards = (entry: Waits) =>
  waitsForAgent(entry) &&
  entry.reasons!.some((r) => !REASONS.includes(r.reason));

/** Entries somebody can decide now, and those that wait for their agent. */
export function byWaiting<T extends Waits>(entries: T[] = []) {
  return {
    decide: entries.filter((e) => !waitsForAgent(e)),
    version: entries.filter(waitsForAgent),
  };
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
