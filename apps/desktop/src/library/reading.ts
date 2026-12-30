import { useCallback, useEffect, useRef, useState } from "react";
import { call, patient, useLoad, type Loaded } from "../common";
import type { Method } from "../common";
import type { Preview } from "./types";

/**
 * `useLoad` that asks again whenever `when` moves (a new commit, a manual refresh) and keeps
 * the last answer for the same key on screen meanwhile, also when the new one fails: an editor
 * must not disappear with the text in it.
 */
export function useKept<T>(
  key: string | null,
  when: string,
  load: () => Promise<T>,
): Loaded<T> {
  const loaded = useLoad(key, () => patient(load));
  const seen = useRef(when);
  const { reload } = loaded;
  useEffect(() => {
    if (seen.current === when) return;
    seen.current = when;
    reload();
  }, [when, reload]);
  const last = useRef<{ key: string | null; data: T } | null>(null);
  if (loaded.data !== undefined) last.current = { key, data: loaded.data };
  return {
    ...loaded,
    data: last.current?.key === key ? last.current.data : undefined,
  };
}

/** Parameters of `library.preview`. */
export type Edit = Record<string, unknown> & {
  action: "write" | "delete" | "rename_id" | "encrypt";
  kind: string;
  id: string;
};
/** Parameters of an operation that answers like `library.preview`. */
export type Params = Record<string, unknown>;
export interface Impact {
  /** The last answer; what it says is only about the text on screen when `fresh`. */
  data?: Preview;
  error?: unknown;
  fresh: boolean;
  /** Work it out again, e.g. after the plan was refused as out of date. */
  again: () => void;
}

/**
 * What an edit would do, following the text as it is typed. One question at a time: a preview
 * holds the machine's lock, so the next one starts when the last has answered.
 */
export function useImpact(
  edit: Params | null,
  when: string,
  delay = 0,
  method: Method = "library.preview",
): Impact {
  const [round, setRound] = useState(0);
  const key = edit && `${round} ${when} ${JSON.stringify(edit)}`;
  const [answer, setAnswer] = useState<{
    key: string;
    data?: Preview;
    error?: unknown;
  } | null>(null);
  const [asking, setAsking] = useState(false);
  const current = useRef(edit);
  current.current = edit;
  const done = answer?.key === key;
  useEffect(() => {
    if (!key || asking || done) return;
    const timer = setTimeout(() => {
      setAsking(true);
      patient(() => call<Preview>(method, current.current!))
        .then(
          (data) => ({ key, data }),
          (error: unknown) => ({ key, error }),
        )
        .then((next) => {
          setAnswer(next);
          setAsking(false);
        });
    }, delay);
    return () => clearTimeout(timer);
  }, [key, asking, done, delay, method]);
  return {
    data: key ? answer?.data : undefined,
    error: key && done ? answer?.error : undefined,
    fresh: key !== null && done && answer?.data !== undefined,
    again: useCallback(() => setRound((n) => n + 1), []),
  };
}
