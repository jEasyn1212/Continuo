import { useCallback, useEffect, useRef, useState } from "react";
import { call, ServiceError, useLoad, type Loaded } from "../common";
import type { Preview } from "./types";

/**
 * Reads take the same short lock on the machine as everything else, so one can answer `busy`
 * while another runs. A read is asked again for a while before anyone is told; a change never
 * is.
 */
export async function patient<T>(read: () => Promise<T>): Promise<T> {
  for (let tries = 0; ; tries++) {
    try {
      return await read();
    } catch (error) {
      const busy = error instanceof ServiceError && error.code === "busy";
      if (!busy || tries === 40) throw error;
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
  }
}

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
  action: "write" | "delete" | "rename_id";
  kind: string;
  id: string;
};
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
export function useImpact(edit: Edit | null, when: string, delay = 0): Impact {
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
      patient(() => call<Preview>("library.preview", current.current!))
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
  }, [key, asking, done, delay]);
  return {
    data: key ? answer?.data : undefined,
    error: key && done ? answer?.error : undefined,
    fresh: key !== null && done && answer?.data !== undefined,
    again: useCallback(() => setRound((n) => n + 1), []),
  };
}
