/**
 * The previews and lists this page needs that are not in the service catalog yet. When the
 * catalog has them, use their names directly with `can()` and delete this file.
 */
import { useConnection, type Availability, type Method } from "../common";

const later = (method: string) => method as Method;
export const RECEIPTS = later("local.receipts");
export const ROLLBACK_PREVIEW = later("local.rollback_preview");
export const RECLAIM_PREVIEW = later("local.reclaim_preview");
export const REVERT_PREVIEW = later("local.takeover_revert_preview");

/** `can()`, but an operation the catalog does not list is missing, not switched off. */
export function useOffered(): (method: Method) => Availability {
  const { can } = useConnection();
  // They all need the same permission as `local.status`.
  return (method) =>
    can(method) === "off" && can("local.status") === "ready"
      ? "not_provided"
      : can(method);
}
