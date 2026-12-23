// Answers of the service, as far as the wizards read them (docs/m1-interfaces.md §12).

export type Destination = "encrypted" | "local_only" | "discard";
export type Kind = "note" | "skill" | "mcp";
export interface Effect {
  kind: string;
  detail: string;
  path?: string;
  entry?: string;
}
export interface Item {
  key: string;
  id: string;
  kind: Kind;
  column: {
    column: "common" | "persona" | "local" | "attention";
    set?: string;
    reason?: string;
  };
  sources: {
    agent: string;
    profile: string | null;
    source: { path: string; locator?: string | null };
    origin: string;
    takeover: string | null;
  }[];
  effects: Effect[];
  secrets: { key: string; field: string; options: Destination[] }[];
  /** The service's own words about encrypting; only where it can be chosen, or for secrets. */
  encryption_prompt: string | null;
  warnings: string[];
  selectable: boolean;
}
export interface Choice {
  id: string;
  set: string;
  encrypt?: boolean;
  secrets?: Record<string, Destination>;
}
export interface BatchPreview {
  digest: string;
  items: Item[];
  skipped: { path: string; reason: string }[];
  effects: Effect[];
  changes: { path: string }[];
  incomplete: string[];
  layout: { layout: string; targets: string[]; selects: boolean };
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
  files: {
    path: string;
    locator?: string | null;
    change: "create" | "modify" | "remove" | "unchanged";
    diff?: string;
  }[];
}

export interface Unverified {
  agent: string;
  capability: string;
  reason: string;
}
export interface TakeoverPlan {
  ready: boolean;
  blockers: { kind: string; target?: string; path?: string; detail: string }[];
  layout: string;
  plan: string;
  effects: Effect[];
  targets: {
    id: string;
    agent: string;
    home: string;
    always_notes: string[];
    on_demand_notes: string[];
    skills: string[];
    vendor_skills: string[];
    mcp: string[];
  }[];
  resources: {
    path: string;
    targets: string[];
    before_sha256: string | null;
    after_sha256: string | null;
    legacy_blocks_replaced?: unknown;
    imported_duplicates_removed?: unknown;
  }[];
  links: { path: string; new_target: string }[];
  legacy_entries: { id: string; name: string; stop_instructions: string }[];
  manual_steps: string[];
  reload_required: string[];
  unverified_native_capabilities: Unverified[];
}
export interface TakeoverResult {
  written_paths: string[];
  manual_steps: string[];
  reload_required: string[];
  unverified_native_capabilities: Unverified[];
}
