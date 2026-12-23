import { expect, test } from "vitest";
import {
  saveStates,
  type LocalStatus,
  type RegionStatus,
  type SyncStatus,
} from "./saveStates";

const sync = (more: Partial<SyncStatus> = {}): SyncStatus => ({
  head: "h1",
  checkout: "h1",
  applied: "h1",
  remote: "h1",
  unpushed: 0,
  oldest: null,
  fetched_at: 1,
  external_changes: 0,
  held: [],
  pins: [],
  conflicts: [],
  notices: [],
  summary: null,
  paused: null,
  failure: null,
  ...more,
});
const local = (...targets: RegionStatus[][]): LocalStatus => ({
  targets: targets.map((regions, n) => ({
    target: `t${n}`,
    agent: "paper",
    regions: regions.map((status) => ({
      region: { target: `t${n}`, path: "a.md", locator: null },
      status,
      actions: [],
      other_targets: [],
    })),
  })),
  unavailable: [],
});
const tones = (s: ReturnType<typeof saveStates>) =>
  [s.saved, s.pushed, s.written, s.reload].map((x) => x.tone);

test("One finished step never stands in for another", () => {
  expect(tones(saveStates(sync(), local(["clean"])))).toEqual([
    "done",
    "done",
    "done",
    "unknown",
  ]);
  expect(
    tones(
      saveStates(sync({ unpushed: 2, external_changes: 1 }), local(["clean"])),
    ),
  ).toEqual(["warn", "todo", "done", "unknown"]);
  expect(tones(saveStates(sync(), local(["clean", "update"])))[2]).toBe("todo");
  expect(tones(saveStates(sync(), local(["update"], ["edited"])))[2]).toBe(
    "warn",
  );
});

test("Nothing written, partly written and unreadable are not called written", () => {
  expect(saveStates(sync(), local([])).written.tone).toBe("unknown");
  expect(saveStates(sync(), local(["clean"], [])).written.tone).toBe("todo");
  expect(
    saveStates(sync(), {
      ...local(["clean"]),
      unavailable: [{ target: "x", error: { code: "blocked", message: "" } }],
    }).written.tone,
  ).toBe("warn");
  expect(saveStates(sync({ applied: null })).written.tone).toBe("unknown");
  expect(saveStates(sync({ held: ["a"] })).written.tone).toBe("todo");
});

test("Whether an agent loaded the files is never claimed", () => {
  for (const s of [saveStates(sync()), saveStates(sync(), local(["clean"]))])
    expect(s.reload.tone).toBe("unknown");
});
