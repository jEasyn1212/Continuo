import { createContext, useContext } from "react";
import type { SyncStatus } from "./saveStates";

export type PageId = "library" | "machine" | "sync";
/** Where on a page to start; only the sync page has more than one place. */
export type Part = "waiting" | "disclosure";
/** `import_more`: a later batch into a library that is in use. */
export type EntryId = "import" | "import_more" | "restore";

export interface Shell {
  /**
   * `sync.status` as last read. `null` while the library cannot be read (`syncError` says why);
   * a page is only shown once a library exists.
   */
  sync: SyncStatus | null;
  syncError: unknown;
  /** Read it again after a change; also reloads the agents and layouts. */
  refresh: () => void;
  refreshing: boolean;
  /** Both ask about unsaved drafts first. */
  openPage: (page: PageId, part?: Part) => void;
  openEntry: (entry: EntryId) => void;
  /** What the page now shown was opened for; another object each time it is opened. */
  part?: { id: Part };
}
export const ShellContext = createContext<Shell | null>(null);
export function useShell(): Shell {
  const shell = useContext(ShellContext);
  if (!shell) throw new Error("Shell is missing");
  return shell;
}
