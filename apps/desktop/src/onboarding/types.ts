// Answers of the service, as far as the wizards read them (docs/m1-interfaces.md §12).
import type { Effect, FileSummary } from "../common";

export type Destination = "encrypted" | "local_only" | "discard";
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
  files: FileSummary[];
}
