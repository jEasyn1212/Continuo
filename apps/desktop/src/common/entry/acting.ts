import { useState } from "react";
import {
  useConnection,
  useLocalAction,
  useSettled,
  type LocalOutcome,
  type Method,
} from "..";

type Result = { kind: "elsewhere" } | { kind: "failed"; error: unknown };
export interface Acting {
  busy: boolean;
  /** Why the last change has no receipt; `null` after a finished or a cancelled one. */
  result: Result | null;
  clear: () => void;
  run: <T>(
    method: Method,
    params: Record<string, unknown>,
  ) => Promise<LocalOutcome<T>>;
}
/**
 * One change at a time, from a preview the person has just seen. `reread` runs whenever what
 * is on screen may be out of date afterwards: done, failed (a step may have been kept, or the
 * answer was lost) and stale. `about` is what the page shows of the thing that is changed
 * (`useSettled`).
 */
export function useActing(reread: () => void, about?: unknown): Acting {
  const action = useLocalAction();
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<Result | null>(null);
  useSettled(result?.kind === "elsewhere", about, () => setResult(null));
  return {
    busy,
    result,
    clear: () => setResult(null),
    async run<T>(method: Method, params: Record<string, unknown>) {
      setBusy(true);
      setResult(null);
      const outcome = await action<T>(method, params);
      setBusy(false);
      if (outcome.status === "elsewhere") setResult({ kind: "elsewhere" });
      if (outcome.status === "failed")
        setResult({ kind: "failed", error: outcome.error });
      if (outcome.status !== "cancelled" && outcome.status !== "elsewhere")
        reread();
      return outcome;
    },
  };
}

/** Whether an entry can be changed from here. */
export function useEditable() {
  const { can } = useConnection();
  return can("library.preview") === "ready" && can("library.write") === "ready";
}
