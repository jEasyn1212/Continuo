/** What the `local.*` operations answer, as far as this page reads it. */
import type {
  Degradation,
  EditedCopy,
  Effect,
  FileSummary,
  KeptPackage,
  LegacyEntry,
  LocalStatus,
  Stopped,
} from "../common";

/** `local.plan`. `binding` is the `plan` of `local.apply`. */
export interface Plan {
  binding: string;
  /** `pause`: an effect nobody can judge, so it cannot be confirmed either. */
  tier: "auto" | "confirm" | "pause";
  effects: Effect[];
  degradations: Degradation[];
  budget: {
    resident_chars: number;
    index_chars: number;
    estimated_tokens: number;
  };
  manual_steps: string[];
  kept_packages?: KeptPackage[];
  files: FileSummary[];
}
/** `local.apply`. No receipt: nothing changed, so nothing can be rolled back. */
export interface Applied {
  backups?: Record<string, string>;
  receipt: string | null;
  writes: number;
  files: FileSummary[];
  recovery?: unknown;
  /** What that recovery left as somebody else changed it. */
  kept?: string[];
}

/** `local.receipts`: the newest first, only those that can still be rolled back. */
export interface Receipt {
  id: string;
  unavailable?: string;
  /** Whose apply it was. One listed for another landing wrote a file that one reads too. */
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
  /** The landings whose apply it takes back. */
  targets?: string[];
  binding: string;
  effects: Effect[];
  files: FileSummary[];
  /** Files other landings came to use since: they stay as they are. */
  kept?: { path: string; targets: string[] }[];
  /** What going back does not bring back, such as a released secret. */
  manual_steps?: string[];
}
export interface RolledBack {
  receipt: string;
  writes: number;
  files: FileSummary[];
  manual_steps?: string[];
}

export type ReclaimAction = "reclaim" | "restore" | "unmanage";
export type Region = LocalStatus["targets"][number]["regions"][number] & {
  /** Library entries this place is written from. */
  candidates: { id: string; kind: string }[];
  /** What the library wants here now; `null`: nothing any more. */
  desired?: string | null;
};
/** `local.reclaim_preview`. `binding` is the `plan` of `local.reclaim`. */
export interface ReclaimPreview {
  binding: string;
  effects: Effect[];
  other_targets: string[];
  native: FileSummary[];
  source: { path: string; diff: string; truncated?: boolean }[];
  /** What was changed by hand: last written → now. `null` when the last content is not kept. */
  edit: { diff: string | null; truncated?: boolean };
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
  /** Which one wrote it, and how to stop that. */
  tool?: string;
  stop?: string;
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
  /** Given back with a takeover and not written since. */
  given_back: { target: string; batch_id: string; at: number }[];
  /** The record is gone, and with it which landings were given back: none is written. */
  lost: boolean;
  /** Links into a copy a revert made, whose content somebody edited: no library has that. */
  edited_copies: EditedCopy[];
  revert_incomplete: {
    batch_id: string;
    reason: string;
    paths: string[];
    recorded_at: number;
  } | null;
}
/** One folder a landing left, by moving or by leaving the layout, with something still in it. */
export interface LeftBehind {
  target: string;
  agent: string;
  home: string;
  /** `waiting`: its removal is not decided yet, and all of it is still in use. */
  state: "left" | "waiting";
  /** Entries of `sync.held`, when `state` is `waiting`. */
  waiting: string[];
  /** Something can go now, with `local.apply` of this target. */
  removable: boolean;
  regions: Region[];
  kept_packages?: KeptPackage[];
  manual_steps: string[];
  /** Only while `state` is `waiting`: it waits for the version of its agent, not for a decision. */
  stopped?: Stopped;
  /** Only while its agent cannot be judged. */
  error?: { code: string; message: string };
}
export interface MachineStatus extends Omit<
  LocalStatus,
  "targets" | "takeover"
> {
  targets: (Omit<LocalStatus["targets"][number], "regions"> & {
    regions: Region[];
    kept_packages?: KeptPackage[];
  })[];
  takeover?: Partial<TakeoverStatus>;
  left?: LeftBehind[];
}

/** `local.recover_preview`. Without `plan` nothing was interrupted. */
export interface Interruption {
  method?: string;
  /** Every file is written; only the record is missing. */
  complete?: boolean;
  files: { path: string; state: "written" | "not_written" | "changed" }[];
  /** Directories it wrote in that are not in their place any more. */
  moved?: string[];
  plan?: string;
  effects?: Effect[];
}
export interface Settled {
  /** Every file had been written: the record was completed and no file changed. */
  finished: boolean;
  restored: string[];
  kept: string[];
}

/** `local.takeover_revert_preview`. */
export interface RevertPreview {
  batch_id: string;
  ready: boolean;
  /** Changed by something else since the takeover; overwritten only when chosen. */
  external_conflicts: string[];
  /** Those of them that cannot be written now, and what helps. */
  unwritable?: { path: string; reason: string }[];
  /** Those of them that can go back to what they were before it. */
  restorable?: string[];
  /** Written by an attempt that stopped: put back first, as before that write. */
  taken_back?: string[];
  plan: string;
  effects: Effect[];
  restore_paths: string[];
  /** As before the takeover already. */
  already_restored: string[];
  /** Stay as they are: chosen, or a directory that has something in it. */
  kept: string[];
  /** Old tools Continuo stopped and starts again. */
  legacy_entries_to_restore: LegacyEntry[];
  /** Landings nothing is written to by itself afterwards. */
  gives_back?: string[];
  /** Agents nothing is written for that read one of these files through a link, in words. */
  read_along?: string[];
  /** Links into the library's checkout that are put back leading to a copy of their own. */
  fixed_links?: string[];
  /** Such copies somebody edited since: each link needs a choice. */
  edited_copies?: EditedCopy[];
  /** Only a person runs these; Continuo never stopped them. */
  legacy_entries_manual: LegacyEntry[];
}
export interface Reverted {
  restored_paths: string[];
  kept_paths: string[];
  /** Changed files that went back, and where what they held is kept. */
  replaced?: { path: string; backup: string | null }[];
  legacy_restored: boolean;
  backup_preserved: string;
  /** The round that brings the checkout to the latest commit again; the revert stands. */
  apply?: { error?: { code: string; message: string } };
}
