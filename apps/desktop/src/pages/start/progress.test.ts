import { beforeEach, expect, test } from "vitest";
import type { SyncStatus } from "../../common";
import { finish, pause, unfinishedEntry } from "./progress";

const sync = (more: object) => ({ head: "c1", ...more }) as SyncStatus;
const save = (more: object) =>
  localStorage.setItem(
    "continuo.onboarding",
    JSON.stringify({
      entry: "restore",
      open: true,
      library: { head: "c1" },
      ...more,
    }),
  );
beforeEach(() => localStorage.clear());

test("A wizard left on screen is found again, for the same library only", () => {
  expect(unfinishedEntry(sync({}))).toBeNull();
  save({});
  expect(unfinishedEntry(sync({}))).toBe("restore");
  expect(unfinishedEntry(sync({ head: "c2" }))).toBeNull();
  expect(unfinishedEntry(null)).toBeNull();
  // Nothing was made yet: the two entries are the start.
  save({ library: null });
  expect(unfinishedEntry(sync({}))).toBeNull();
});

test("Once the service names the library, its name decides and not its commit", () => {
  save({ library: { id: "one", head: "c1" } });
  expect(unfinishedEntry(sync({ repo_id: "one", head: "c9" }))).toBe("restore");
  expect(unfinishedEntry(sync({ repo_id: "two" }))).toBeNull();
});

test("Leaving on purpose or finishing never leads back", () => {
  save({});
  pause();
  expect(unfinishedEntry(sync({}))).toBeNull();
  expect(localStorage.getItem("continuo.onboarding")).toContain("restore");
  save({});
  finish();
  expect(unfinishedEntry(sync({}))).toBeNull();
});

test("A damaged or foreign record is ignored", () => {
  for (const text of ["{", "null", '{"entry":"other","open":true}']) {
    localStorage.setItem("continuo.onboarding", text);
    expect(unfinishedEntry(sync({}))).toBeNull();
  }
});
