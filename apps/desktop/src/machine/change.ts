import { useState, type ReactNode } from "react";
import { useLocalAction, useSettled, type Method } from "../common";

/** What stays on the page after a change: its receipt, or why there is none. */
export type Result =
  | { kind: "done"; receipt: ReactNode }
  | { kind: "elsewhere" }
  | { kind: "failed"; error: unknown };

export interface Change {
  busy: boolean;
  result: Result | null;
  clear: () => void;
  run: <T>(
    method: Method,
    params: Record<string, unknown>,
    receipt: (data: T) => ReactNode,
  ) => Promise<void>;
}

/**
 * One change at a time, from a preview the person has just seen. `reread` runs whenever the
 * page may be out of date afterwards: done, failed (a step may have been kept, or the answer
 * was lost) and stale, where the preview on screen is no longer the one to confirm. `about` is
 * what the page shows of the thing that is changed (`useSettled`).
 */
export function useChange(reread: () => void, about?: unknown): Change {
  const action = useLocalAction();
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<Result | null>(null);
  useSettled(result?.kind === "elsewhere", about, () => setResult(null));
  return {
    busy,
    result,
    clear: () => setResult(null),
    async run<T>(
      method: Method,
      params: Record<string, unknown>,
      receipt: (data: T) => ReactNode,
    ) {
      if (busy) return;
      setBusy(true);
      setResult(null);
      const outcome = await action<T>(method, params);
      setBusy(false);
      if (outcome.status === "cancelled") return;
      if (outcome.status === "done")
        setResult({ kind: "done", receipt: receipt(outcome.data) });
      else if (outcome.status === "failed")
        setResult({ kind: "failed", error: outcome.error });
      else if (outcome.status === "elsewhere") {
        setResult({ kind: "elsewhere" });
        return;
      }
      reread();
    },
  };
}
