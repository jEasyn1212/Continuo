import { useCallback, useEffect, useRef, useState } from "react";

/**
 * Guards imperative requests (a preview button, a save). `begin()` makes every earlier request
 * stale and returns a check for this one; leaving the component makes them all stale.
 *
 *     const isCurrent = latest.begin();
 *     const plan = await call("local.plan", { target });
 *     if (!isCurrent()) return;
 */
export function useLatest() {
  const serial = useRef(0);
  useEffect(
    () => () => {
      serial.current++;
    },
    [],
  );
  return useRef({
    begin() {
      const mine = ++serial.current;
      return () => mine === serial.current;
    },
    invalidate() {
      serial.current++;
    },
  }).current;
}

export interface Loaded<T> {
  data: T | undefined;
  error: unknown;
  loading: boolean;
  /** Ask again; the current data stays on screen until the new answer arrives. */
  reload: () => void;
}

/** How soon an answer that some agents' versions are still missing from is asked for again. */
const AGAIN = 1000;
/**
 * Asking an agent for its version can take seconds, and the service does not keep a page
 * waiting for it: `asking` names the agents whose version is still to come.
 */
const incomplete = (data: unknown) =>
  !!(data as { asking?: string[] } | null | undefined)?.asking?.length;

/**
 * Loads what `key` names and reloads when it changes. An answer is only ever shown under the
 * key it was asked for, so a slow answer for the previous entry never replaces the new one,
 * and the previous entry's data is gone in the same render the key changes. `null` loads
 * nothing. An answer that is still missing versions is on screen at once and replaced as they
 * come, without the page looking busy.
 */
export function useLoad<T>(
  key: string | null,
  load: () => Promise<T>,
): Loaded<T> {
  const [round, setRound] = useState(0);
  const [state, setState] = useState<{
    key: string | null;
    data?: T;
    error?: unknown;
    loading: boolean;
  }>({ key: null, loading: false });
  const latest = useLatest();
  const loader = useRef(load);
  loader.current = load;
  useEffect(() => {
    if (key === null) return;
    const isCurrent = latest.begin();
    setState((old) =>
      old.key === key ? { ...old, loading: true } : { key, loading: true },
    );
    loader.current().then(
      (data) => isCurrent() && setState({ key, data, loading: false }),
      (error) => isCurrent() && setState({ key, error, loading: false }),
    );
    return () => latest.invalidate();
  }, [key, round, latest]);
  useEffect(() => {
    if (state.key !== key || state.loading || !incomplete(state.data)) return;
    let stale = false;
    const answer = (next: { data?: T; error?: unknown }) => {
      if (!stale) setState({ key, ...next, loading: false });
    };
    const timer = setTimeout(
      () =>
        loader.current().then(
          (data) => answer({ data }),
          (error) => answer({ error }),
        ),
      AGAIN,
    );
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [key, state]);
  const reload = useCallback(() => setRound((n) => n + 1), []);
  const fresh = state.key === key;
  return {
    data: fresh ? state.data : undefined,
    error: fresh ? state.error : undefined,
    loading: key !== null && (!fresh || state.loading),
    reload,
  };
}
