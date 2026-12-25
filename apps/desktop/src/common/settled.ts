import { useEffect, useRef } from "react";

/**
 * Drops a notice that nothing was changed yet once it is no longer true: the person confirmed in
 * the App or a terminal, and what was read since is not what it was when the notice came up.
 * `about` is what the page shows of the thing it was for, `null` or `undefined` while unread.
 */
export function useSettled(waiting: boolean, about: unknown, drop: () => void) {
  const now = about == null ? null : JSON.stringify(about);
  const then = useRef<string | null>(null);
  useEffect(() => {
    if (!waiting) then.current = null;
    else if (now !== null && then.current === null) then.current = now;
    else if (now !== null && then.current !== now) drop();
  });
}
