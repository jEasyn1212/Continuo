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
  expect(saveStates(sync(), local()).written.tone).toBe("unknown");
  expect(
    saveStates(sync(), {
      ...local(["clean"]),
      unavailable: [{ target: "x", error: { code: "blocked", message: "" } }],
    }).written.tone,
  ).toBe("warn");
  expect(saveStates(sync({ applied: null })).written.tone).toBe("unknown");
  expect(saveStates(sync({ held: ["a"] })).written.tone).toBe("todo");
});

test("Abandoned landings need takeover even if the library checkout is current", () => {
  const here = local([], ["clean"]);
  here.targets[0].abandoned = "放弃过，要重新交接才会继续写";
  const written = saveStates(sync(), here).written;
  expect(written.tone).toBe("warn");
  expect(written.text).toContain("重新交接");
});

test("A landing the library has nothing for was written all the same", () => {
  expect(saveStates(sync(), local([])).written).toEqual({
    tone: "done",
    text: "现在没有要写的内容",
  });
  expect(saveStates(sync(), local(["clean"], [])).written).toEqual({
    tone: "done",
    text: "配置文件已写",
  });
});

test("A landing nobody applied yet is neither a failure nor a backlog", () => {
  const all = local(["blocked"], ["update"]);
  for (const t of all.targets) t.not_started = true;
  expect(saveStates(sync(), all).written).toEqual({
    tone: "unknown",
    text: "还没有写进 agent，写入或交接以后才会自动更新",
  });
  const one = local(["clean"], ["update"]);
  one.targets[1].not_started = true;
  expect(saveStates(sync(), one).written.tone).toBe("done");
});

test("An agent stopped by its version is that, and not so many places to look after", () => {
  const all = local(["blocked", "blocked"], ["clean"]);
  all.targets[0].stopped = {
    agent: "codex",
    reason: "version_unknown",
    what: "认不出 Codex 的版本",
    next: "",
  };
  expect(saveStates(sync(), all).written).toEqual({
    tone: "warn",
    text: "有 1 个 agent 因为版本的原因先不写",
  });
});

test("An agent that is still being asked for its version is not a problem", () => {
  const all = local(["clean"], ["clean"]);
  all.targets[0].stopped = {
    agent: "hermes",
    reason: "asking",
    what: "正在问 Hermes 的版本",
    next: "",
  };
  expect(saveStates(sync(), all).written).toEqual({
    tone: "unknown",
    text: "正在问 1 个 agent 的版本",
  });
});

test("What the library dropped but this machine still has is not called written", () => {
  const { tone, text } = saveStates(
    sync({ held: ["a"] }),
    local(["clean", "remove"], ["update"]),
  ).written;
  expect(tone).toBe("todo");
  expect(text).toBe("有 1 处更新、1 处移除还没写入");
  expect(saveStates(sync(), local(["remove"])).written.text).toBe(
    "有 1 处移除还没写入",
  );
  // A state of a newer service: nobody can say, so it is not called done either.
  const newer = local(["clean", "something_new" as RegionStatus]);
  expect(saveStates(sync(), newer).written.tone).toBe("unknown");
});

test("Whether an agent loaded the files is never claimed", () => {
  for (const s of [saveStates(sync()), saveStates(sync(), local(["clean"]))])
    expect(s.reload.tone).toBe("unknown");
});
