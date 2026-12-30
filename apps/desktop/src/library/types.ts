import type { CodeChange, Unresolved } from "../common";

/** What the page lists; `set` and `layout` only say where these are used. */
export type Kind = "note" | "skill" | "mcp";
export type Use = "always" | "on_demand" | "manual" | "skill" | "mcp";

/** One row of `library.list`. Encrypted entries have nothing but this. */
export interface Row {
  kind: Kind | "set" | "layout";
  id: string;
  title: string;
  description?: string;
  /** Digest of the content; sent back as `expected`. */
  version: string;
  /** `only`: the agents a set keeps it for; absent when every agent gets it. */
  sets: { id: string; use: Use; when?: string; only?: string[] }[];
  layouts: string[];
  encrypted: boolean;
  vendor: boolean;
  /** Why the head of this skill cannot be read; it is not written to any agent like this. */
  unreadable?: string;
  /** Skills that bring this one along. */
  required_by?: string[];
  /** The set every landing gets. */
  common?: boolean;
}
export interface Listing {
  head: string;
  entries: Row[];
}

/** `library.read`. */
export interface Entry extends Row {
  path: string;
  content: string | null;
  unavailable?: "encrypted" | "binary" | "too_large";
  fields?: Record<string, unknown>;
  files?: { path: string; sha256: string; executable: boolean; len: number }[];
  /** Where each stored variant of a third-party skill comes from. */
  pins?: Pin[];
}
export interface Pin {
  variant: string;
  repo: string;
  /** The branch to look at for a newer version; `null`: the default one of the source. */
  branch?: string | null;
  commit: string;
  subdir: string;
  license: string;
}

export interface Effect {
  kind: string;
  detail: string;
  path?: string;
  entry?: string;
}
export interface FileChange {
  path: string;
  /** Which part of the file; absent when Continuo owns all of it. */
  locator?: string | null;
  change: "create" | "modify" | "remove" | "unchanged";
  diff?: string;
  unavailable?: "encrypted" | "binary" | "too_large";
  truncated?: boolean;
  /** Whether the file can be run afterwards, when that changes. */
  executable?: boolean;
}
export type Class = "auto" | "confirm" | "ask" | "pause";
export interface Reason {
  reason: string;
  kind?: string;
}
export interface Budget {
  resident_chars: number;
  index_chars: number;
}
/** One landing of this machine that an edit reaches. */
export interface Reached {
  target: string;
  title: string | null;
  agent: string | null;
  /** `target:slot:id`; empty when only `also` brings the landing here. */
  items: string[];
  class: Class;
  reasons: Reason[];
  effects: Effect[];
  budget: { before: Budget | null; after: Budget | null };
  files: FileChange[];
  waiting?: string[];
  also?: { item: string; class: Class; reasons: Reason[] }[];
  error?: { code: string; message: string };
}
/** `library.preview`. */
export interface Preview {
  /** Empty for an encryption, whose own confirmation binds it. */
  plan: string;
  version: string | null;
  unchanged: boolean;
  assurance: null | "presence" | "owner";
  effects: Effect[];
  changes: FileChange[];
  sets: { id: string; use: Use }[];
  layouts: string[];
  targets: Reached[];
  /** Landings this edit cannot be worked out for now, and why. */
  unresolved?: Unresolved[];
  /** Of an encryption: what it does not undo, and the landings that go on reading the entry. */
  notice?: string;
  readers?: string[];
  /** Files other accounts may read now, which the encryption makes private; text unchanged. */
  tightens?: { path: string; from: string; why?: string }[];
}
/** `library.encrypt`. Both lists are absent where the service leaves the files as they are. */
export interface Encrypted {
  tightened?: string[];
  not_tightened?: { path: string; reason: string; why?: string }[];
  /** Where the plain text still is, and what could not be cleared. */
  notice?: string;
  /** The round on this machine right after it. */
  apply?: Written["apply"];
}

/** `vendor.preview_update`: the same for the snapshot of a newer commit. */
export interface Update extends Preview {
  source: {
    repo: string;
    license: string;
    from_branch?: string | null;
    branch?: string | null;
    from_commit: string;
    commit: string;
    /** Files that cannot be read as text, by path in the skill. */
    binaries: string[];
  };
}

/** Where skills behind an address come from. */
export interface Origin {
  /** The repository alone, as the lock records it. */
  repo: string;
  host: string;
  name: string;
  /** What a later update looks at; `null`: the default one. */
  branch: string | null;
  tag: string | null;
  commit: string;
  date: string | null;
  folder: string;
}
/** One skill in somebody else's repository. */
export interface Offer {
  path: string;
  /** The ID it would get. */
  id: string;
  name: string | null;
  description: string | null;
  files: {
    path: string;
    size: number;
    kind: "text" | "program" | "binary" | "link";
  }[];
  size: number;
  programs: number;
  binaries: number;
  license: string;
  needs: { what: string; text: string }[];
  /** Git's own settings, which are not stored. */
  left_out: string[];
  /** Files that only name what Git LFS holds elsewhere. */
  pointers: string[];
  /** Why it cannot be stored. */
  problem: string | null;
  /** The ID it already has in the library. */
  stored_as: string | null;
  taken: "used" | "deleted" | null;
}
/** `vendor.preview_add` before skills are chosen. */
export interface Seen {
  source: Origin;
  skills: Offer[];
  /** Skills that are not listed. */
  more: number;
}

/** `library.write`, `delete` and `rename_id`. `apply` is `null` when nothing was written. */
export interface Written {
  written: boolean;
  version: string | null;
  apply: {
    applied?: { target: string; slot: string; id: string }[];
    unreachable?: { target: string; reason: string }[];
    /** Everything that waits on this machine; `new`: only since this change. */
    held?: {
      item: string;
      key: { target: string; slot: string; id: string };
      new?: boolean;
      reasons?: { reason: string }[];
      unreachable?: object;
    }[];
    code_changes?: CodeChange[] | null;
    /** Landings nobody applied or took over on this computer yet: left alone. */
    not_started?: string[];
    /** Landings an earlier tool writes in again: left alone until that is gone. */
    written_back?: string[];
    error?: { code: string; message: string };
  } | null;
}

/** One landing of `compose.preview`. */
export interface Composed {
  target: string;
  agent: string;
  always: string[];
  on_demand: { id: string; when?: string; paths?: string[] }[];
  manual: string[];
  skills: { id: string }[];
  mcp: string[];
  budget: Budget;
  sources: {
    kind: Kind;
    id: string;
    set: string;
    required_by?: string | null;
  }[];
  error?: undefined;
}
export interface Composition {
  layout: string;
  targets: (
    Composed | { target: string; error: { code: string; message: string } }
  )[];
}
