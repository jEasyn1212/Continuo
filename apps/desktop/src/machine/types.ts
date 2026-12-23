/** What the `local.*` operations answer, as far as this page reads it. */
import type { LocalStatus } from "../common";

export interface Effect {
  kind: string;
  path?: string;
  entry?: string;
  detail: string;
}
export interface FileSummary {
  path: string;
  locator?: string;
  change: "create" | "modify" | "remove" | "unchanged";
  /** Screened for credentials; a structured file only names its keys. */
  diff?: string;
}

/** `local.plan`. `binding` is the `plan` of `local.apply`. */
export interface Plan {
  binding: string;
  /** `pause`: an effect nobody can judge, so it cannot be confirmed either. */
  tier: "auto" | "confirm" | "pause";
  effects: Effect[];
  degradations: {
    item: string;
    support: "native" | "simulated" | "skipped" | "blocked";
    reason: string;
  }[];
  budget: {
    resident_chars: number;
    index_chars: number;
    estimated_tokens: number;
  };
  manual_steps: string[];
  files: FileSummary[];
}
/** `local.apply`. No receipt: nothing changed, so nothing can be rolled back. */
export interface Applied {
  receipt: string | null;
  writes: number;
  files: FileSummary[];
  recovery?: unknown;
}

/** `local.receipts`: the newest first, only those that can still be rolled back. */
export interface Receipt {
  id: string;
  targets: string[];
  files: { path: string; change: FileSummary["change"] }[];
  /** `round`: written after a sync; `takeover`: undone as a whole batch only. */
  kind: "apply" | "round" | "takeover";
  latest: boolean;
  at?: number;
}
/** `local.rollback_preview`. `binding` is the `plan` of `local.rollback`. */
export interface RollbackPreview {
  receipt: string;
  binding: string;
  effects: Effect[];
  files: FileSummary[];
}
export interface RolledBack {
  receipt: string;
  writes: number;
  files: FileSummary[];
}

export type ReclaimAction = "reclaim" | "restore" | "unmanage";
export type Region = LocalStatus["targets"][number]["regions"][number] & {
  /** Library entries this place is written from. */
  candidates: { id: string; kind: string }[];
};
/** `local.reclaim_preview`. `binding` is the `plan` of `local.reclaim`. */
export interface ReclaimPreview {
  binding: string;
  effects: Effect[];
  other_targets: string[];
  native: FileSummary[];
  source: { path: string; diff: string }[];
  /** What was changed by hand: last written → now. */
  edit: string;
}
export interface Reclaimed {
  action: ReclaimAction;
  commit: string | null;
  receipt: string | null;
  /** How writing the reclaimed source went; the reclaim itself is kept either way. */
  apply?: { error?: { code: string; message: string } } | null;
}

export interface Alert {
  batch_id: string;
  path: string;
  targets: string[];
  marker: string;
}
export interface TakeoverStatus {
  alerts: Alert[];
  paused_targets: string[];
  active: {
    batch_id: string;
    layout: string;
    targets: string[];
    created_at: number;
    backup_path: string;
  } | null;
  revert_incomplete: {
    batch_id: string;
    reason: string;
    paths: string[];
    recorded_at: number;
  } | null;
}
export interface MachineStatus extends Omit<
  LocalStatus,
  "targets" | "takeover"
> {
  targets: { target: string; agent: string; regions: Region[] }[];
  takeover?: Partial<TakeoverStatus>;
}

export interface LegacyEntry {
  id: string;
  name: string;
  kind: string;
  state: "manual_only" | "active" | "writing" | "paused" | "unknown";
  stop_instructions: string;
  note: string;
}
/** `local.takeover_preview`. */
export interface TakeoverPreview {
  ready: boolean;
  blockers: { kind: string; target?: string; path?: string; detail: string }[];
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
    degradations: Plan["degradations"];
  }[];
  resources: {
    path: string;
    targets: string[];
    before_sha256: string | null;
    after_sha256: string | null;
    legacy_blocks_replaced: { tool: string }[];
    imported_duplicates_removed: number;
    diff?: string;
  }[];
  links: {
    path: string;
    original_target?: string;
    new_target?: string;
  }[];
  legacy_entries: LegacyEntry[];
  manual_steps: string[];
  reload_required: string[];
  unverified_native_capabilities: { agent: string; reason: string }[];
  backup_root?: string;
}
export interface TakenOver {
  batch_id: string;
  backup_path: string;
  written_paths: string[];
  reload_required: string[];
  manual_steps: string[];
}
/** `local.takeover_revert_preview`. */
export interface RevertPreview {
  batch_id: string;
  ready: boolean;
  /** Changed by something else since the takeover; never overwritten. */
  external_conflicts: string[];
  plan: string;
  effects: Effect[];
  restore_paths: string[];
  legacy_entries_to_restore: LegacyEntry[];
}
export interface Reverted {
  restored_paths: string[];
  legacy_restored: boolean;
  backup_preserved: string;
}
