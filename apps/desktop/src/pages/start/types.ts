// Answers of the service, as far as the wizards read them (docs/m1-interfaces.md §12).
import type { Effect, FileSummary } from "../../common";

export type Destination = "encrypted" | "local_only" | "discard" | "plain";
export type Kind = "note" | "skill" | "mcp";
export interface Item {
  key: string;
  id: string;
  kind: Kind;
  column: {
    column: "common" | "persona" | "local" | "attention";
    set?: string;
    reason?: string;
  };
  /** The service's advice, with what it rests on; not for what stays on this machine. */
  suggestion?: {
    set: string;
    /** Agents to limit it to; empty means every agent. */
    only: string[];
    basis: "shared" | "persona" | "one_agent";
  } | null;
  sources: {
    agent: string;
    profile: string | null;
    persona?: string | null;
    source: { path: string; locator?: string | null };
    origin: string;
    takeover: string | null;
  }[];
  /** A skill link that leads elsewhere: its text only, nothing there was read. */
  external?: { path: string; manifest: string | null } | null;
  /** Of a third-party skill: what the lock will record, by variant. */
  pins?: {
    variant: string;
    repo: string;
    branch?: string | null;
    commit: string;
    subdir: string;
    license: string;
  }[];
  effects: Effect[];
  secrets: {
    key: string;
    field: string;
    options: Destination[];
    uncertain?: boolean;
    notice?: string | null;
  }[];
  /** The service's own words about encrypting; only where it can be chosen, or for secrets. */
  encryption_prompt: string | null;
  warnings: string[];
  /** Why the connection could get none of its secrets after a takeover; also in `warnings`. */
  grant_warning?: string | null;
  selectable: boolean;
  /** Why this skill cannot be read as it is: the file and the line, in the service's words. */
  unreadable?: string | null;
  /** Quotes around the description would cure it; the two texts only come to a person. */
  quote?: { line: number; before?: string; after?: string } | null;
}
/** Something found here that the library has already. */
export interface Existing {
  kind: Kind;
  /** Its name in the library, and the one it was found with. */
  id: string;
  found_as: string;
  sources: Item["sources"];
  compared: "same" | "except_secrets" | "name_only";
  sets: { set: string; only: string[] }[];
}
/** One file (or setting) that is not the same in the library and here. */
export interface Difference {
  path: string;
  library: string | null;
  found: string | null;
  omitted:
    | "encrypted"
    | "third_party"
    | "deleted"
    | "secret"
    | "binary"
    | "large"
    | "permission"
    | "setting"
    | null;
}
export interface Choice {
  id: string;
  set: string;
  only?: string[];
  encrypt?: boolean;
  secrets?: Record<string, Destination>;
  encrypt_all_secrets?: boolean;
  /** Store it with the description in quotes; the only way to import what has `quote`. */
  quote_description?: boolean;
}
/** Folders the person named for one third-party skill, and what they filled in. */
export interface VendorGrant {
  sources: { agent: string; path: string }[];
  manifest?: string;
  repo?: string;
  license?: string;
  /** The branch to look at for newer versions. */
  branch?: string;
}
/** What the service found for one grant. */
export interface VendorView {
  id: string;
  repo: string | null;
  /** What the source list says; only followed when the person takes it. */
  listed_branch?: string | null;
  missing: ("checkout" | "repo")[];
  problem: string | null;
  warnings: string[];
}
/** One ticked configuration, in the order it was asked for. */
export interface SourceView {
  agent: string;
  root: string;
  native_profile: string | null;
  persona: string | null;
  from: "chosen" | "layout" | "profile" | "none";
  /** Every profile of the agent reads it, so it cannot belong to one persona. */
  shared: boolean;
  /** The layout has a landing for it already. */
  bound?: boolean;
}
/** A configuration the service may not read. The others go on without it. */
export interface RefusedSource {
  /** Which one of the request, from 0. */
  source: number;
  agent: string;
  root: string;
  native_profile: string | null;
  path: string;
  reason: string;
}
export interface Landing {
  id: string;
  agent: string;
  native_profile: string | null;
  persona: string | null;
}
export interface LayoutConflict {
  kind: "other_set" | "shared_root";
  target: string | null;
  agent: string;
  home: string;
  native_profile: string | null;
  bound: string | null;
  wanted: string | null;
}
export interface BatchPreview {
  digest: string;
  items: Item[];
  skipped: { path: string; reason: string }[];
  existing?: Existing[];
  /** Both contents of a name the library uses for something else, by `Item.key`. */
  differences?: Record<string, Difference[]>;
  effects: Effect[];
  changes: { path: string }[];
  incomplete: string[];
  /** The configurations it read, in the order asked for. */
  sources: SourceView[];
  refused?: RefusedSource[];
  vendors: VendorView[];
  /** Where each chosen entry lands on this machine; no targets: nowhere. */
  reach: { key: string; targets: string[] }[];
  layout: {
    layout: string;
    targets: string[];
    filled: string[];
    selects: boolean;
    conflicts: LayoutConflict[];
    landings: Landing[];
  };
}
export interface BatchResult {
  commit: string;
  published: boolean;
  incomplete: string[];
}

/**
 * What the service is about to add to `sync.status`. Until it does, the wizard falls back to
 * what the person typed and says so.
 */
export interface LibraryFacts {
  repo_id?: string;
  /** The address was checked with the person, even if nothing was pushed yet. */
  remote_configured?: boolean;
  /** Without credentials. */
  remote_url?: string | null;
}
export interface DeviceList {
  /** Not given by every version of the service. */
  this_device?: { id: string } | null;
  recipients: { devices: { id: string }[] } | null;
}
export interface JoinResult {
  /** Present while this machine cannot open the library's encrypted content. */
  enrollment?: { reason: string } | null;
}
export interface SyncRun {
  remote: string | null;
  /** What applying the round left to the person. */
  apply?: { manual_steps?: string[] } | null;
}

export interface LayoutChange {
  added: { id: string }[];
  digest: string;
}
export interface Plan {
  binding: string;
  effects: Effect[];
  degradations: unknown[];
  manual_steps: string[];
  files: FileSummary[];
}
