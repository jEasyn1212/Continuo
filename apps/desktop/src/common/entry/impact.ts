import { oneLine } from "..";
import type { FileChange, Preview } from "./types";

export const landingName = (row: { title: string | null; target: string }) =>
  oneLine(row.title ?? row.target);

/** Landings the edit itself reaches; the others only have something older waiting. */
export const reached = (preview: Preview) =>
  preview.targets.filter((t) => t.items.length);

export interface Spot extends FileChange {
  readers: string[];
}
/**
 * Places in native files, each once: several landings may read the same file, and one save
 * writes it once.
 */
export function spots(preview: Preview): Spot[] {
  const found = new Map<string, Spot>();
  for (const row of reached(preview))
    for (const file of row.files) {
      if (file.change === "unchanged") continue;
      const key = JSON.stringify([file.path, file.locator, file.diff]);
      const spot = found.get(key);
      if (spot) spot.readers.push(landingName(row));
      else found.set(key, { ...file, readers: [landingName(row)] });
    }
  return [...found.values()];
}
