import { useEffect, useRef, useState } from "react";
import { patient, useLoad, useShell, type LocalOutcome } from "../../common";

/**
 * Most reads of a wizard take the local lock for a moment. So they run one after another, wait
 * for another program to finish, and a change starts after them.
 */
let queue: Promise<unknown> = Promise.resolve();
function inTurn<T>(load: () => Promise<T>): Promise<T> {
  const turn = queue.then(() => patient(load));
  queue = turn.catch(() => {});
  return turn;
}

/**
 * `useLoad` that also reads again after every refresh of the shell: what was done in a terminal
 * need not have moved the library, so its commit alone cannot tell.
 */
export function useFresh<T>(key: string | null, load: () => Promise<T>) {
  const { sync } = useShell();
  const loaded = useLoad(key, () => inTurn(load));
  const { reload } = loaded;
  const seen = useRef(sync);
  useEffect(() => {
    if (seen.current === sync) return;
    seen.current = sync;
    reload();
  }, [sync, reload]);
  return loaded;
}
/** The last answer, so that a step does not close and reopen while it is read again. */
export function useKept<T>(value: T | undefined): T | undefined {
  const last = useRef(value);
  if (value !== undefined) last.current = value;
  return last.current;
}

type End = "cancelled" | "elsewhere" | "stale" | "failed";
export interface Change {
  /** Something is being changed, or what it changed is being read again. */
  busy: boolean;
  end: End | null;
  error: unknown;
  go: <T>(
    act: () => Promise<LocalOutcome<T>>,
    done?: (data: T) => void,
  ) => Promise<LocalOutcome<T>>;
}

/** Runs one change of a step, remembers how it ended and reads everything again after it. */
export function useChange(): Change {
  const { refresh, refreshing } = useShell();
  const [state, setState] = useState<{
    running: boolean;
    end: End | null;
    error?: unknown;
  }>({ running: false, end: null });
  return {
    busy: state.running || refreshing,
    end: state.end,
    error: state.error,
    async go(act, done) {
      setState({ running: true, end: null });
      await queue;
      const outcome = await act();
      setState({
        running: false,
        end: outcome.status === "done" ? null : outcome.status,
        error: outcome.status === "failed" ? outcome.error : undefined,
      });
      if (outcome.status === "done") done?.(outcome.data);
      if (["done", "failed", "stale"].includes(outcome.status)) refresh();
      return outcome;
    },
  };
}
