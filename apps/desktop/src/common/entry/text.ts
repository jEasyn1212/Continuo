import { useLayoutEffect, useState } from "react";
import type { Entry } from "./types";

export interface Draft {
  /** The version the draft started from. */
  base: Entry | null;
  text: string;
  dirty: boolean;
  /** Another version appeared while this one was being edited; one of them has to be chosen. */
  theirs: Entry | null;
  edit: (text: string) => void;
  /** Back to the version in the library. */
  reset: () => void;
  keepMine: () => void;
  /** `also`: what else of the entry is different now. `now`: the text, when it was put back. */
  saved: (version: string | null, also?: Partial<Entry>, now?: string) => void;
}
/**
 * The text being edited, against the version it started from. Reading the entry again never
 * overwrites a draft: a version nobody here has seen is put next to it.
 */
export function useText(read: Entry | undefined): Draft {
  const [base, setBase] = useState<Entry | null>(null);
  const [text, setText] = useState("");
  const [theirs, setTheirs] = useState<Entry | null>(null);
  const dirty = !!base && text !== base.content;
  const was = base?.content ?? "";
  const windows = was.includes("\r\n") && !/(^|[^\r])\n/.test(was);
  // Before anything can be clicked or typed: later, this would answer for an older state.
  useLayoutEffect(() => {
    if (!read || typeof read.content !== "string") return;
    const same = read.content === base?.content || read.content === text;
    if (!dirty || same) {
      // Also a save whose answer was lost: the text turns out to be there.
      setBase(read);
      if (!dirty) setText(read.content);
      setTheirs(null);
    } else setTheirs(read);
    // Only a new answer moves the draft, not typing.
  }, [read]);
  return {
    base,
    text,
    dirty,
    theirs,
    // A text area only knows line feeds; a file of Windows lines keeps them.
    edit: (next) => setText(windows ? next.replace(/\r?\n/g, "\r\n") : next),
    reset() {
      const to = theirs ?? base;
      if (!to) return;
      setBase(to);
      setText(to.content ?? "");
      setTheirs(null);
    },
    keepMine() {
      setBase(theirs);
      setTheirs(null);
    },
    saved(version, also, now = text) {
      setText(now);
      setBase(
        (old) =>
          old && {
            ...old,
            ...also,
            content: now,
            version: version ?? old.version,
          },
      );
    },
  };
}
