import { useCallback, useEffect, useState } from "react";
import { useShell, type EntryId, type SyncStatus } from "../../common";
import type { Choice, LibraryFacts, VendorGrant } from "./types";

const KEY = "continuo.onboarding";

/** One landing that needs one secret for one of its connections. */
export interface Dependent {
  target: string;
  agent: string;
  connection: string;
  secret: string;
}
/** What the person decided about one found item. */
export interface Pick extends Choice {
  on: boolean;
}
/**
 * Where a wizard was left: what the person typed and chose, never a content or a secret.
 * What has been done is always read from the service; this only fills in what it cannot tell.
 */
export interface Progress {
  entry: EntryId;
  /** On screen when it was last seen, so the next start may lead back to it. */
  open: boolean;
  /** The library it belongs to; `null` until there is one. */
  library: { id?: string; head: string } | null;
  repo: string;
  device: string;
  remote: string;
  /** Agent configurations left out, and the choices by item. */
  excluded: string[];
  /** Configurations read although the service doubts that they are in use. */
  added: string[];
  /** What each configuration is used for, where the person said so. */
  personas: Record<string, string>;
  /** Only what the person changed; the rest follows the service's suggestion. */
  picks: Record<string, Partial<Pick>>;
  /** Third-party skills whose folder may be read, by name. */
  vendors: Record<string, VendorGrant>;
  reviewing: boolean;
  remoteLater: boolean;
  imported: boolean;
  incomplete: string[];
  takeoverLater: boolean;
  keysSkipped: boolean;
  written: boolean;
  connections: Dependent[];
  granted: string[];
  /** What syncing here left to the person. */
  byHand: string[];
}

const fresh = (entry: EntryId): Progress => ({
  entry,
  open: true,
  library: null,
  repo: "~/continuo",
  device: "",
  remote: "",
  excluded: [],
  added: [],
  personas: {},
  picks: {},
  vendors: {},
  reviewing: false,
  remoteLater: false,
  imported: false,
  incomplete: [],
  takeoverLater: false,
  keysSkipped: false,
  written: false,
  connections: [],
  granted: [],
  byHand: [],
});

function read(): Progress | null {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? "null");
    return ["import", "import_more", "restore"].includes(saved?.entry)
      ? { ...fresh(saved.entry), ...saved }
      : null;
  } catch {
    return null; // No storage, or not ours: start from what the service says.
  }
}
function write(progress: Progress | null) {
  try {
    if (progress) localStorage.setItem(KEY, JSON.stringify(progress));
    else localStorage.removeItem(KEY);
  } catch {
    /* The wizard still works; it only cannot be found again after a restart. */
  }
}

/** The service will name the library (`repo_id`); until then its commit has to do. */
const idOf = (sync: SyncStatus) => (sync as LibraryFacts).repo_id;
const same = (seen: NonNullable<Progress["library"]>, sync: SyncStatus) => {
  const id = idOf(sync);
  return seen.id && id ? seen.id === id : seen.head === sync.head;
};

/**
 * The entry to lead back to at the start: only a wizard that was left on screen for this very
 * library. A finished one, another library or a lost one is `null`; before there is a library,
 * the two entries are the start and what was typed is still there.
 */
export function unfinishedEntry(sync: SyncStatus | null): EntryId | null {
  const saved = read();
  return saved?.open && saved.library && sync && same(saved.library, sync)
    ? saved.entry
    : null;
}

/** The wizard's own record, kept across restarts. */
export function useProgress(entry: EntryId) {
  const { sync } = useShell();
  const [progress, setProgress] = useState<Progress>(() => {
    const saved = read();
    if (saved?.entry !== entry) return fresh(entry);
    if (saved.library ? sync && same(saved.library, sync) : true)
      return { ...saved, open: true };
    // Another library: only what was typed is still of use.
    const { repo, device, remote } = saved;
    return { ...fresh(entry), repo, device, remote };
  });
  const id = sync ? idOf(sync) : undefined;
  const head = sync?.head;
  // Which library it is about is written with everything else, so one cannot be there alone.
  useEffect(
    () => write(head ? { ...progress, library: { id, head } } : progress),
    [progress, id, head],
  );
  const update = useCallback(
    (patch: Partial<Progress> | ((old: Progress) => Partial<Progress>)) =>
      setProgress((old) => ({
        ...old,
        ...(typeof patch === "function" ? patch(old) : patch),
      })),
    [],
  );
  return { progress, update };
}
export type Update = ReturnType<typeof useProgress>["update"];

/** Leaving on purpose: keep the record, but do not lead back to it at the next start. */
export function pause() {
  const saved = read();
  if (saved) write({ ...saved, open: false });
}
export const finish = () => write(null);
