import { createContext, useContext } from "react";
import type { SyncStatus } from "./saveStates";

/** The seven entries of the side bar. */
export type PageId =
  | "todo"
  | "prompts"
  | "skills"
  | "connections"
  | "agents"
  | "sync"
  | "settings";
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
  /** Both ask about unsaved drafts first. `path`: where on the page, as its address has it. */
  openPage: (page: PageId, ...path: string[]) => void;
  openEntry: (entry: EntryId) => void;
}
/** What acknowledging the first-use text starts, in the App only. */
export const SYNCS_ITSELF =
  "点「知道了」以后，App 会自己同步：打开时、每 5 分钟，还有保存后半分钟。";
export const ShellContext = createContext<Shell | null>(null);
export function useShell(): Shell {
  const shell = useContext(ShellContext);
  if (!shell) throw new Error("Shell is missing");
  return shell;
}
