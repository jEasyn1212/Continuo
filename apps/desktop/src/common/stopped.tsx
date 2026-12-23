import { visible } from "./visible";

/**
 * Why nothing is written for an agent now although nothing is wrong with the library: its
 * version is not known, not supported, or it did not say it this time. The words are the ones
 * of the takeover preview.
 */
export interface Stopped {
  agent: string;
  reason: "no_answer" | "version_unknown" | "version_unsupported";
  /** What is wrong, without a full stop. */
  what: string;
  /** What to do, in whole sentences. */
  next: string;
}
const REASONS = ["no_answer", "version_unknown", "version_unsupported"];

/** Whether an entry waits for its agent, not for a decision. */
export const waitsForAgent = (reasons: { reason: string }[]) =>
  reasons.some((r) => REASONS.includes(r.reason));

/** The one way to show it. Several landings of an agent are one thing to do. */
export function AgentStops({ items }: { items?: Stopped[] }) {
  const each = new Map(items?.map((s) => [`${s.what}\0${s.next}`, s]));
  return [...each].map(([key, { what, next }]) => (
    <div key={key} className="notice warn">
      <strong>{visible(what)}，所以先不写它</strong>
      <p>
        {visible(next)}
        内容没有问题，不用在这里决定什么。改好以后再同步一次，就会接着写。
      </p>
    </div>
  ));
}
